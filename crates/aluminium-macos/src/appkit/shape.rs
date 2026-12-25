//! `Shape`: a vector path drawn by the view's own backing layer, a
//! `CAShapeLayer`.
//!
//! The path is in view-box coordinates; it is rebuilt scaled to the view's
//! bounds whenever the frame or the path changes, so the stroke keeps its
//! width in points (the layer strokes the scaled path). The view is
//! flipped, like the view box (y down). Fill and stroke colours resolve for
//! the view's appearance and again when it changes.
//!
//! A gradient replaces the fill: it is drawn into an image the size of the
//! frame, clipped to the path, which becomes the layer's contents. Core
//! Animation draws a shape layer's contents below its stroke, so the stroke
//! stays on top. AppKit is told to leave the contents alone
//! (`NSViewLayerContentsRedrawPolicy::Never`): it does not call
//! `updateLayer` on a view backed by a shape layer.

use std::cell::{Cell, RefCell};
use std::rc::Weak;

use aluminium_core::protocol::{
    FillRule, LineCap, LineJoin, LinearGradient, PathCommand, PointerMask, Prop, Rgba, ShapePath,
    Stroke,
};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAccessibility, NSAccessibilityImageRole, NSColor, NSView, NSViewLayerContentsRedrawPolicy,
};
use objc2_core_foundation::{CFRetained, CGPoint, CGSize};
use objc2_core_graphics::{
    kCGColorSpaceSRGB, CGBitmapContextCreate, CGBitmapContextCreateImage, CGColorSpace, CGContext,
    CGGradient, CGGradientDrawingOptions, CGImage, CGImageAlphaInfo, CGMutablePath,
};
use objc2_foundation::{NSCopying, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{
    kCAFillRuleEvenOdd, kCAFillRuleNonZero, kCALineCapButt, kCALineCapRound, kCALineCapSquare,
    kCALineJoinBevel, kCALineJoinMiter, kCALineJoinRound, CALayer, CAShapeLayer,
};

use super::app::Shared;
use super::color::{ns_color, set_layer_color, srgb, LayerColor};
use super::widget::{NativeWidget, WidgetEntry};

pub(super) fn create_shape(mtm: MainThreadMarker, shared: Weak<Shared>) -> NativeWidget {
    let view = ShapeView::new(mtm, shared);
    view.setWantsLayer(true);
    // The contents are a gradient's image, which this view puts there.
    view.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::Never);
    if let Some(layer) = view.shape_layer() {
        // Content is clipped to the frame.
        layer.setMasksToBounds(true);
    }
    // A shape layer fills black by default; nothing is drawn until a fill
    // or stroke arrives.
    set_layer_color(&view, &view, LayerColor::Fill, None);
    NativeWidget::Shape(view)
}

/// Apply a shape prop: the path, fill, gradient, stroke and opacity.
pub(super) fn apply_prop(entry: &mut WidgetEntry, prop: Prop) {
    let NativeWidget::Shape(view) = &entry.widget else {
        return;
    };
    match prop {
        Prop::Path(path) => {
            if let Err(error) = path.validate() {
                super::violation(format_args!("invalid Path: {error}"));
                return;
            }
            *view.ivars().path.borrow_mut() = Some(path);
            view.update_path();
        }
        Prop::Fill(color) => {
            *view.ivars().fill.borrow_mut() = color.map(ns_color);
            view.refresh_colors();
        }
        Prop::Gradient(gradient) => {
            if let Some(bad) = gradient.as_ref().filter(|g| !g.is_valid()) {
                super::violation(format_args!("invalid Gradient: {bad:?}"));
                return;
            }
            *view.ivars().gradient.borrow_mut() = gradient;
            view.refresh_colors();
            view.draw_gradient();
        }
        Prop::Stroke(stroke) => {
            *view.ivars().stroke.borrow_mut() = stroke.map(|s| (ns_color(s.color), s));
            view.apply_stroke();
        }
        Prop::Opacity(opacity) => view.setAlphaValue(f64::from(opacity.clamp(0.0, 1.0))),
        _ => {}
    }
}

pub(super) struct ShapeViewIvars {
    shared: Weak<Shared>,
    path: RefCell<Option<ShapePath>>,
    fill: RefCell<Option<Retained<NSColor>>>,
    /// Drawn in the fill's place while set.
    gradient: RefCell<Option<LinearGradient>>,
    /// The scale the gradient's image was last drawn at.
    drawn_scale: Cell<f64>,
    stroke: RefCell<Option<(Retained<NSColor>, Stroke)>>,
    pointer: Cell<PointerMask>,
    /// `AccessibilityHidden`: no element, labelled or not.
    a11y_hidden: Cell<bool>,
}

define_class!(
    #[unsafe(super = NSView)]
    #[thread_kind = MainThreadOnly]
    #[name = "AluminiumShapeView"]
    #[ivars = ShapeViewIvars]
    pub(super) struct ShapeView;

    // SAFETY: `NSObjectProtocol` has no safety requirements.
    unsafe impl NSObjectProtocol for ShapeView {}

    impl ShapeView {
        // SAFETY (each method): overrides NSView's method with the same
        // signature.
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method_id(makeBackingLayer))]
        fn make_backing_layer(&self) -> Retained<CALayer> {
            Retained::into_super(CAShapeLayer::new())
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            // SAFETY: the superclass implementation, same argument.
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.update_path();
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn view_did_change_effective_appearance(&self) {
            // SAFETY: the superclass implementation takes no arguments.
            let _: () = unsafe { msg_send![super(self), viewDidChangeEffectiveAppearance] };
            self.refresh_colors();
        }

        /// The window moved to a screen of another scale.
        #[unsafe(method(viewDidChangeBackingProperties))]
        fn view_did_change_backing_properties(&self) {
            // SAFETY: the superclass implementation takes no arguments.
            let _: () = unsafe { msg_send![super(self), viewDidChangeBackingProperties] };
            self.draw_gradient();
        }

        /// The view joined a window, perhaps of another scale.
        #[unsafe(method(viewDidMoveToWindow))]
        fn view_did_move_to_window(&self) {
            // SAFETY: the superclass implementation takes no arguments.
            let _: () = unsafe { msg_send![super(self), viewDidMoveToWindow] };
            if self.ivars().drawn_scale.get() != self.scale() {
                self.draw_gradient();
            }
        }

        /// Transparent to AppKit's hit test unless the shape takes the
        /// pointer (see `pointer.rs`).
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, point: NSPoint) -> Option<Retained<NSView>> {
            // SAFETY: the superclass implementation, same argument.
            let hit: Option<Retained<NSView>> = unsafe { msg_send![super(self), hitTest: point] };
            let takes = super::pointer::takes_pointer(self.ivars().pointer.get(), false)
                || self.ivars().shared.upgrade().is_some_and(|s| s.hit_all.get());
            hit.filter(|_| takes)
        }

        /// A decoration without a label; an image with one, unless hidden.
        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            !self.ivars().a11y_hidden.get()
                && self.accessibilityLabel().is_some_and(|label| label.length() > 0)
        }

        #[unsafe(method_id(accessibilityRole))]
        fn accessibility_role(&self) -> Option<Retained<NSString>> {
            // SAFETY: AppKit's role constant, read on the main thread.
            Some(unsafe { NSAccessibilityImageRole }.copy())
        }
    }
);

impl ShapeView {
    pub(super) fn set_a11y_hidden(&self, hidden: bool) {
        self.ivars().a11y_hidden.set(hidden);
    }

    fn new(mtm: MainThreadMarker, shared: Weak<Shared>) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(ShapeViewIvars {
            shared,
            path: RefCell::new(None),
            fill: RefCell::new(None),
            gradient: RefCell::new(None),
            drawn_scale: Cell::new(1.0),
            stroke: RefCell::new(None),
            pointer: Cell::new(PointerMask::NONE),
            a11y_hidden: Cell::new(false),
        });
        // SAFETY: NSView's designated initialiser.
        unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] }
    }

    /// The backing `CAShapeLayer`.
    pub(super) fn shape_layer(&self) -> Option<Retained<CAShapeLayer>> {
        self.layer()?.downcast::<CAShapeLayer>().ok()
    }

    pub(super) fn set_pointer_mask(&self, mask: PointerMask) {
        self.ivars().pointer.set(mask);
    }

    /// The window's pixels a point.
    fn scale(&self) -> f64 {
        self.window().map_or(1.0, |w| w.backingScaleFactor())
    }

    /// Put the gradient, drawn at the window's scale, in the layer's
    /// contents; nothing without one, or for one that is a plain colour
    /// (the layer's fill, see `refresh_colors`).
    fn draw_gradient(&self) {
        let Some(layer) = self.shape_layer() else {
            return;
        };
        let scale = self.scale();
        let ivars = self.ivars();
        ivars.drawn_scale.set(scale);
        let image = match (&*ivars.gradient.borrow(), &*ivars.path.borrow()) {
            (Some(gradient), Some(path)) if gradient.solid().is_none() => {
                gradient_image(gradient, path, self.bounds().size, scale)
            }
            _ => None,
        };
        // SAFETY: a CGImage is a CoreFoundation object, which `contents`
        // takes; the layer keeps it.
        unsafe {
            layer.setContents(
                image
                    .as_deref()
                    .map(|i| &*(i as *const CGImage).cast::<AnyObject>()),
            )
        };
    }

    /// Rebuild the layer's path for the current path and bounds.
    fn update_path(&self) {
        self.draw_gradient();
        let Some(layer) = self.shape_layer() else {
            return;
        };
        let path = self.ivars().path.borrow();
        let Some(path) = path.as_ref() else {
            layer.setPath(None);
            return;
        };
        let size = self.bounds().size;
        let sx = size.width / f64::from(path.view_box.width);
        let sy = size.height / f64::from(path.view_box.height);
        layer.setPath(Some(&scaled_path(path, sx, sy)));
        // SAFETY: the fill rule constants are immutable strings exported by
        // Core Animation.
        layer.setFillRule(unsafe {
            match path.fill_rule {
                FillRule::EvenOdd => kCAFillRuleEvenOdd,
                _ => kCAFillRuleNonZero,
            }
        });
    }

    fn apply_stroke(&self) {
        let Some(layer) = self.shape_layer() else {
            return;
        };
        if let Some((_, stroke)) = self.ivars().stroke.borrow().as_ref() {
            layer.setLineWidth(f64::from(stroke.width));
            // SAFETY: the cap and join constants are immutable strings
            // exported by Core Animation.
            unsafe {
                layer.setLineCap(match stroke.cap {
                    LineCap::Round => kCALineCapRound,
                    LineCap::Square => kCALineCapSquare,
                    _ => kCALineCapButt,
                });
                layer.setLineJoin(match stroke.join {
                    LineJoin::Round => kCALineJoinRound,
                    LineJoin::Bevel => kCALineJoinBevel,
                    _ => kCALineJoinMiter,
                });
            }
        }
        self.refresh_colors();
    }

    /// Resolve the fill and stroke colours for the current appearance.
    fn refresh_colors(&self) {
        let fill = match self.ivars().gradient.borrow().as_ref() {
            Some(gradient) => gradient.solid().map(srgb),
            None => self.ivars().fill.borrow().clone(),
        };
        let stroke = self
            .ivars()
            .stroke
            .borrow()
            .as_ref()
            .map(|(c, _)| c.clone());
        set_layer_color(self, self, LayerColor::Fill, fill.as_deref());
        set_layer_color(self, self, LayerColor::Stroke, stroke.as_deref());
    }
}

/// The most pixels along a side of a gradient's image; a larger shape's is
/// stretched to it.
const MAX_IMAGE_SIDE: f64 = 8192.0;

/// `gradient` across a frame of `size` points, clipped to `path`, at
/// `scale` pixels a point. `None` for an empty frame.
fn gradient_image(
    gradient: &LinearGradient,
    path: &ShapePath,
    size: CGSize,
    scale: f64,
) -> Option<CFRetained<CGImage>> {
    if size.width <= 0.0 || size.height <= 0.0 {
        return None;
    }
    let side = |points: f64| (points * scale).ceil().clamp(1.0, MAX_IMAGE_SIDE);
    let (width, height) = (side(size.width), side(size.height));
    // SAFETY: a colour space name Core Graphics exports.
    let space = CGColorSpace::with_name(Some(unsafe { kCGColorSpaceSRGB }))?;
    // SAFETY: with no data pointer and no row length, Core Graphics
    // allocates the bitmap; the format is one it supports.
    let context = unsafe {
        CGBitmapContextCreate(
            std::ptr::null_mut(),
            width as usize,
            height as usize,
            8,
            0,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }?;
    let context = Some(&*context);
    // The frame's points, y down as the path's, over the whole image.
    CGContext::translate_ctm(context, 0.0, height);
    CGContext::scale_ctm(context, width / size.width, -height / size.height);
    let scaled = scaled_path(
        path,
        size.width / f64::from(path.view_box.width),
        size.height / f64::from(path.view_box.height),
    );
    CGContext::add_path(context, Some(&scaled));
    match path.fill_rule {
        FillRule::EvenOdd => CGContext::eo_clip(context),
        _ => CGContext::clip(context),
    }
    let unit = |channel: u8| f64::from(channel) / 255.0;
    let components: Vec<f64> = gradient
        .stops
        .iter()
        .flat_map(|stop| {
            let Rgba { r, g, b, a } = stop.color;
            [unit(r), unit(g), unit(b), unit(a)]
        })
        .collect();
    let offsets: Vec<f64> = gradient.stops.iter().map(|s| f64::from(s.offset)).collect();
    // SAFETY: four components and one location for each of the stops, copied
    // before the call returns.
    let ramp = unsafe {
        CGGradient::with_color_components(
            Some(&space),
            components.as_ptr(),
            offsets.as_ptr(),
            offsets.len(),
        )
    }?;
    let at =
        |(x, y): (f32, f32)| CGPoint::new(f64::from(x) * size.width, f64::from(y) * size.height);
    CGContext::draw_linear_gradient(
        context,
        Some(&ramp),
        at(gradient.from),
        at(gradient.to),
        CGGradientDrawingOptions::DrawsBeforeStartLocation
            | CGGradientDrawingOptions::DrawsAfterEndLocation,
    );
    CGBitmapContextCreateImage(context)
}

/// `path` as a `CGPath`, each point scaled by `(sx, sy)`.
pub(super) fn scaled_path(
    path: &ShapePath,
    sx: f64,
    sy: f64,
) -> objc2_core_foundation::CFRetained<CGMutablePath> {
    let cg = CGMutablePath::new();
    let p = |x: f32, y: f32| (f64::from(x) * sx, f64::from(y) * sy);
    let none = std::ptr::null();
    for command in &path.commands {
        // SAFETY: each call appends to a path this function owns, with no
        // transform (a null pointer is allowed).
        unsafe {
            match *command {
                PathCommand::MoveTo { x, y } => {
                    let (x, y) = p(x, y);
                    CGMutablePath::move_to_point(Some(&cg), none, x, y);
                }
                PathCommand::LineTo { x, y } => {
                    let (x, y) = p(x, y);
                    CGMutablePath::add_line_to_point(Some(&cg), none, x, y);
                }
                PathCommand::QuadTo { cx, cy, x, y } => {
                    let ((cx, cy), (x, y)) = (p(cx, cy), p(x, y));
                    CGMutablePath::add_quad_curve_to_point(Some(&cg), none, cx, cy, x, y);
                }
                PathCommand::CubicTo {
                    c1x,
                    c1y,
                    c2x,
                    c2y,
                    x,
                    y,
                } => {
                    let ((c1x, c1y), (c2x, c2y), (x, y)) = (p(c1x, c1y), p(c2x, c2y), p(x, y));
                    CGMutablePath::add_curve_to_point(Some(&cg), none, c1x, c1y, c2x, c2y, x, y);
                }
                PathCommand::Close => CGMutablePath::close_subpath(Some(&cg)),
                other => aluminium_core::unhandled!("appkit", "PathCommand", &other),
            }
        }
    }
    cg
}
