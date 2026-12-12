//! `Shape`: a vector path drawn by the view's own backing layer, a
//! `CAShapeLayer`.
//!
//! The path is in view-box coordinates; it is rebuilt scaled to the view's
//! bounds whenever the frame or the path changes, so the stroke keeps its
//! width in points (the layer strokes the scaled path). The view is
//! flipped, like the view box (y down). Fill and stroke colours resolve for
//! the view's appearance and again when it changes.

use std::cell::{Cell, RefCell};
use std::rc::Weak;

use aluminium_core::protocol::{
    FillRule, LineCap, LineJoin, PathCommand, PointerMask, Prop, ShapePath, Stroke,
};
use objc2::rc::Retained;
use objc2::{define_class, msg_send, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSAccessibility, NSAccessibilityImageRole, NSColor, NSView};
use objc2_core_graphics::CGMutablePath;
use objc2_foundation::{NSCopying, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString};
use objc2_quartz_core::{
    kCAFillRuleEvenOdd, kCAFillRuleNonZero, kCALineCapButt, kCALineCapRound, kCALineCapSquare,
    kCALineJoinBevel, kCALineJoinMiter, kCALineJoinRound, CALayer, CAShapeLayer,
};

use super::app::Shared;
use super::color::{ns_color, set_layer_color, LayerColor};
use super::widget::{NativeWidget, WidgetEntry};

pub(super) fn create_shape(mtm: MainThreadMarker, shared: Weak<Shared>) -> NativeWidget {
    let view = ShapeView::new(mtm, shared);
    view.setWantsLayer(true);
    if let Some(layer) = view.shape_layer() {
        // Content is clipped to the frame.
        layer.setMasksToBounds(true);
    }
    // A shape layer fills black by default; nothing is drawn until a fill
    // or stroke arrives.
    set_layer_color(&view, &view, LayerColor::Fill, None);
    NativeWidget::Shape(view)
}

/// Apply a shape prop: the path, fill, stroke and opacity.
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

    /// Rebuild the layer's path for the current path and bounds.
    fn update_path(&self) {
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
        let fill = self.ivars().fill.borrow().clone();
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
