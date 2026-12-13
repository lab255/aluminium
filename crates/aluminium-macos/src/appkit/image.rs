//! Images: file-backed and SF Symbol images on a layer-backed view.

use std::cell::{Cell, RefCell};

use aluminium_core::protocol::{ColorValue, ImageFit, Prop};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSColor, NSColorSpace, NSImage, NSView};
use objc2_foundation::{ns_string, NSObjectProtocol, NSRect, NSSize, NSString};

use super::color::{ns_color, with_appearance_of};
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
            view.apply_fit();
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
            view.apply_fit();
            view.update_symbol_image();
        }
        // A semantic icon is its SF Symbol (`icons.rs`); `None` empties the
        // image.
        Prop::Icon(icon) => {
            let name = icon.and_then(super::icons::sf_symbol);
            let cleared = name.is_none();
            *view.ivars().symbol.borrow_mut() = name.map(str::to_string);
            view.apply_fit();
            if cleared {
                if let Some(layer) = backing_layer(view) {
                    // SAFETY: `contents` accepts nil.
                    let _: () =
                        unsafe { msg_send![&*layer, setContents: Option::<&AnyObject>::None] };
                }
            } else {
                view.update_symbol_image();
            }
        }
        Prop::ImageTint(color) => {
            *view.ivars().tint.borrow_mut() = Some(color);
            view.update_symbol_image();
        }
        Prop::Fit(fit) => {
            // An unknown fit keeps the current gravity.
            if gravity_for(fit).is_some() {
                view.ivars().fit.set(fit);
                view.apply_fit();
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
    /// `Prop::Fit`, applied to file images. A symbol is drawn at the point
    /// size that fits the frame and centred, never scaled.
    fit: Cell<ImageFit>,
    /// The box and scale the symbol was last rendered for, so a frame
    /// change re-renders it only when its size or the display changed.
    rendered_for: Cell<Option<(NSSize, f64)>>,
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

        /// Moved to a display with another scale: render the symbol at it.
        // SAFETY: overrides the NSView method with the same signature.
        #[unsafe(method(viewDidChangeBackingProperties))]
        fn view_did_change_backing_properties(&self) {
            // SAFETY: the superclass implementation takes no arguments.
            let _: () = unsafe { msg_send![super(self), viewDidChangeBackingProperties] };
            self.rerender_if_changed();
        }

        /// A symbol is rendered for its box: a new size renders it again.
        // SAFETY: overrides the NSView method with the same signature.
        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            // SAFETY: the superclass implementation, same argument.
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.rerender_if_changed();
        }

        /// A symbol in a list row is clamped to the row icon metric, which
        /// depends on where the view is.
        // SAFETY: overrides the NSView method with the same signature.
        #[unsafe(method(viewDidMoveToSuperview))]
        fn view_did_move_to_superview(&self) {
            // SAFETY: the superclass implementation takes no arguments.
            let _: () = unsafe { msg_send![super(self), viewDidMoveToSuperview] };
            self.ivars().rendered_for.set(None);
            self.apply_fit();
            self.rerender_if_changed();
        }
    }
);

impl ImageView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ImageViewIvars {
            symbol: RefCell::new(None),
            tint: RefCell::new(None),
            fit: Cell::new(ImageFit::Contain),
            rendered_for: Cell::new(None),
        });
        // SAFETY: `NSView`'s designated initializer, called on an allocated
        // instance with initialized ivars.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// The SF Symbol shown, if any.
    pub(super) fn symbol(&self) -> Option<String> {
        self.ivars().symbol.borrow().clone()
    }

    /// The layer's gravity: the app's `Fit`, except for a symbol rendered
    /// to fit (see `update_symbol_image`), which is centred. A symbol is
    /// rendered to fit when it is contained, or a list row's icon; a
    /// symbol that covers or stretches its frame is scaled by the layer,
    /// as any image is.
    fn apply_fit(&self) {
        let fit = self.ivars().fit.get();
        let fitted = self.ivars().symbol.borrow().is_some()
            && (fit == ImageFit::Contain || super::surface::in_list_row(self));
        let gravity = if fitted {
            Some(ns_string!("center"))
        } else {
            gravity_for(fit)
        };
        if let (Some(layer), Some(gravity)) = (backing_layer(self), gravity) {
            // SAFETY: `contentsGravity` is a copied NSString property.
            let _: () = unsafe { msg_send![&*layer, setContentsGravity: gravity] };
        }
    }

    /// The box a symbol is drawn in: the view's bounds, clamped to the row
    /// icon metric when the image sits in a list row (a `ListItem`
    /// surface), whatever frame the layout gave it.
    pub(super) fn symbol_box(&self) -> NSSize {
        let size = self.bounds().size;
        if super::surface::in_list_row(self) {
            NSSize::new(
                size.width.min(super::icons::ROW_ICON_BOX),
                size.height.min(super::icons::ROW_ICON_BOX),
            )
        } else {
            size
        }
    }

    /// The backing scale the view draws at.
    fn scale(&self) -> f64 {
        self.window().map_or(2.0, |w| w.backingScaleFactor())
    }

    fn rerender_if_changed(&self) {
        if self.ivars().symbol.borrow().is_none() {
            return;
        }
        let now = (self.symbol_box(), self.scale());
        if self.ivars().rendered_for.get() != Some(now) {
            self.update_symbol_image();
        }
    }

    /// Render the symbol, if one is shown, into the layer under this view's
    /// effective appearance, so its colours match the window it is in. It
    /// is rendered at the point size that fills its box ([`symbol_box`]),
    /// shrunk until it fits, at the window's backing scale, and the layer
    /// shows it centred and unscaled: crisp at any frame size.
    ///
    /// [`symbol_box`]: Self::symbol_box
    fn update_symbol_image(&self) {
        let Some(name) = self.ivars().symbol.borrow().clone() else {
            return;
        };
        let tint = *self.ivars().tint.borrow();
        let Some(layer) = backing_layer(self) else {
            return;
        };
        let target = self.symbol_box();
        let scale = self.scale();
        self.ivars().rendered_for.set(Some((target, scale)));
        with_appearance_of(self, || {
            let dynamic = match tint {
                Some(color) => ns_color(color),
                None => NSColor::secondaryLabelColor(),
            };
            // Resolve the colour now, under this view's appearance. A
            // dynamic colour would be resolved later, when Core Animation
            // renders the layer, under whatever appearance is current then
            // (the app's, not this window's).
            let color = dynamic
                .colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())
                .unwrap_or(dynamic);
            let image = fitted_symbol(&name, target, &color);
            if image.is_none() {
                eprintln!("aluminium-macos: unknown SF Symbol {name:?}");
            }
            set_layer_image(&layer, image.as_deref(), scale);
        });
    }
}

/// SF Symbol `name` at the largest point size that fits `target` (all of
/// it when `target` is empty: the symbol's natural size), tinted `color`.
pub(super) fn fitted_symbol(
    name: &str,
    target: NSSize,
    color: &NSColor,
) -> Option<Retained<NSImage>> {
    use super::icons::{point_size_for, symbol_image};
    if target.width < 1.0 || target.height < 1.0 {
        return symbol_image(name, None, Some(color));
    }
    let mut points = point_size_for(target.width, target.height);
    let mut image = symbol_image(name, Some(points), Some(color))?;
    // A wide or tall symbol overflows the box at that size: shrink it by
    // the overflow, once (sizes scale linearly with the point size).
    let size = image.size();
    let over = (size.width / target.width).max(size.height / target.height);
    if over > 1.0 {
        points /= over;
        image = symbol_image(name, Some(points), Some(color))?;
    }
    Some(image)
}

/// Show `image` in `layer` at `scale`: the image's own representation for
/// that scale, as AppKit recommends for layer contents, so a vector symbol
/// is rasterised at device resolution rather than scaled.
fn set_layer_image(layer: &AnyObject, image: Option<&NSImage>, scale: f64) {
    match image {
        Some(image) => {
            let contents_scale = image.recommendedLayerContentsScale(scale);
            let contents = image.layerContentsForContentsScale(contents_scale);
            // SAFETY: `contentsScale` is a CGFloat property and `contents`
            // takes the object `layerContentsForContentsScale:` returns.
            unsafe {
                let _: () = msg_send![layer, setContentsScale: contents_scale];
                let _: () = msg_send![layer, setContents: &*contents];
            }
        }
        None => {
            // SAFETY: `contents` accepts nil.
            let _: () = unsafe { msg_send![layer, setContents: Option::<&AnyObject>::None] };
        }
    }
}
