//! `AluminiumShape`: the native widget behind `WidgetKind::Shape`.
//!
//! It draws a `ShapePath` with cairo in a snapshot cairo node: the path's
//! view box is scaled to the widget's size on each axis independently, the
//! fill, or the gradient that replaces it, is drawn first, then the stroke,
//! centred on the path, with a width in logical points that the view box does
//! not scale. Everything is clipped to the frame (the parent canvas also clips
//! each child to its frame). GSK renders a cairo node at the surface's scale,
//! so the result is crisp at any backing scale.
//!
//! A shape takes no focus. It takes pointer input only while it reports
//! pointer events (`set_can_target`); otherwise a press goes through to
//! what is beneath, per the contract's hit-testing rule.

use aluminium_core::protocol::{
    FillRule, LineCap, LineJoin, LinearGradient, PathCommand, ShapePath,
};
use gtk4::cairo;
use gtk4::gdk;
use gtk4::glib;
use gtk4::graphene;
use gtk4::prelude::*;
use gtk4::subclass::prelude::*;
use std::cell::{Cell, RefCell};

/// A resolved stroke.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct StrokeStyle {
    pub color: gdk::RGBA,
    pub width: f32,
    pub cap: LineCap,
    pub join: LineJoin,
}

/// What a shape paints with (the animatable part).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct ShapePaint {
    pub fill: Option<gdk::RGBA>,
    pub stroke: Option<StrokeStyle>,
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Shape {
        pub(super) path: RefCell<Option<ShapePath>>,
        pub(super) paint: Cell<ShapePaint>,
        /// Drawn in the fill's place while set. It does not animate.
        pub(super) gradient: RefCell<Option<LinearGradient>>,
        /// The exact (fractional) frame size its canvas gave it. The path
        /// is scaled to that, not to the whole-pixel allocation, whose far
        /// edges the frame cuts off.
        pub(super) exact_size: Cell<Option<(f32, f32)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Shape {
        const NAME: &'static str = "AluminiumShape";
        type Type = super::Shape;
        type ParentType = gtk4::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("alu-shape");
            klass.set_accessible_role(gtk4::AccessibleRole::Img);
        }
    }

    impl ObjectImpl for Shape {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_focusable(false);
            obj.set_can_target(false);
        }
    }

    impl WidgetImpl for Shape {
        fn measure(&self, _orientation: gtk4::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            // The core sizes the shape (at its view box by default).
            (0, 0, -1, -1)
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let obj = self.obj();
            let allocated = (obj.width() as f32, obj.height() as f32);
            let (width, height) = self.exact_size.get().unwrap_or(allocated);
            let path = self.path.borrow();
            let Some(path) = path.as_ref() else {
                return;
            };
            let paint = self.paint.get();
            let gradient = self.gradient.borrow();
            let empty = paint.fill.is_none() && paint.stroke.is_none() && gradient.is_none();
            if empty || width <= 0.0 || height <= 0.0 {
                return;
            }
            let bounds = graphene::Rect::new(0.0, 0.0, width, height);
            let cr = snapshot.append_cairo(&bounds);
            draw(&cr, path, paint, gradient.as_ref(), width, height);
        }
    }
}

/// `gradient` across a frame of `width` × `height`. Cairo interpolates each
/// component, and alpha, on its own, as the contract has it.
fn pattern(gradient: &LinearGradient, width: f32, height: f32) -> cairo::LinearGradient {
    let at = |(x, y): (f32, f32)| (f64::from(x * width), f64::from(y * height));
    let ((x0, y0), (x1, y1)) = (at(gradient.from), at(gradient.to));
    let pattern = cairo::LinearGradient::new(x0, y0, x1, y1);
    // The first and last colours run on.
    pattern.set_extend(cairo::Extend::Pad);
    let unit = |channel: u8| f64::from(channel) / 255.0;
    let stop = |offset: f32, c: aluminium_core::Rgba| {
        pattern.add_color_stop_rgba(
            f64::from(offset),
            unit(c.r),
            unit(c.g),
            unit(c.b),
            unit(c.a),
        )
    };
    match gradient.solid() {
        // No line to run along, which cairo draws as its average colour.
        Some(color) => stop(0.0, color),
        None => gradient.stops.iter().for_each(|s| stop(s.offset, s.color)),
    }
    pattern
}

/// Trace `path` scaled to `width` × `height`, then fill and stroke it.
fn draw(
    cr: &cairo::Context,
    path: &ShapePath,
    paint: ShapePaint,
    gradient: Option<&LinearGradient>,
    width: f32,
    height: f32,
) {
    let sx = f64::from(width / path.view_box.width);
    let sy = f64::from(height / path.view_box.height);
    cr.rectangle(0.0, 0.0, f64::from(width), f64::from(height));
    cr.clip();
    let pt = |x: f32, y: f32| (f64::from(x) * sx, f64::from(y) * sy);
    // The current point, for converting quadratic curves to cubic ones.
    let mut current = (0.0, 0.0);
    let mut start = (0.0, 0.0);
    for command in &path.commands {
        match *command {
            PathCommand::MoveTo { x, y } => {
                let p = pt(x, y);
                cr.move_to(p.0, p.1);
                current = p;
                start = p;
            }
            PathCommand::LineTo { x, y } => {
                let p = pt(x, y);
                cr.line_to(p.0, p.1);
                current = p;
            }
            PathCommand::QuadTo { cx, cy, x, y } => {
                let c = pt(cx, cy);
                let p = pt(x, y);
                // The cubic with the same curve: control points two thirds
                // of the way from each end to the quadratic's control.
                let c1 = (
                    current.0 + 2.0 / 3.0 * (c.0 - current.0),
                    current.1 + 2.0 / 3.0 * (c.1 - current.1),
                );
                let c2 = (p.0 + 2.0 / 3.0 * (c.0 - p.0), p.1 + 2.0 / 3.0 * (c.1 - p.1));
                cr.curve_to(c1.0, c1.1, c2.0, c2.1, p.0, p.1);
                current = p;
            }
            PathCommand::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            } => {
                let c1 = pt(c1x, c1y);
                let c2 = pt(c2x, c2y);
                let p = pt(x, y);
                cr.curve_to(c1.0, c1.1, c2.0, c2.1, p.0, p.1);
                current = p;
            }
            PathCommand::Close => {
                cr.close_path();
                current = start;
            }
            other => aluminium_core::unhandled!("gtk", "PathCommand", &other),
        }
    }
    cr.set_fill_rule(match path.fill_rule {
        FillRule::EvenOdd => cairo::FillRule::EvenOdd,
        _ => cairo::FillRule::Winding,
    });
    let source = |color: gdk::RGBA| {
        cr.set_source_rgba(
            f64::from(color.red()),
            f64::from(color.green()),
            f64::from(color.blue()),
            f64::from(color.alpha()),
        )
    };
    if let Some(gradient) = gradient {
        let _ = cr.set_source(pattern(gradient, width, height));
        let _ = cr.fill_preserve();
    } else if let Some(fill) = paint.fill {
        source(fill);
        let _ = cr.fill_preserve();
    }
    if let Some(stroke) = paint.stroke {
        source(stroke.color);
        cr.set_line_width(f64::from(stroke.width));
        cr.set_line_cap(match stroke.cap {
            LineCap::Round => cairo::LineCap::Round,
            LineCap::Square => cairo::LineCap::Square,
            _ => cairo::LineCap::Butt,
        });
        cr.set_line_join(match stroke.join {
            LineJoin::Round => cairo::LineJoin::Round,
            LineJoin::Bevel => cairo::LineJoin::Bevel,
            _ => cairo::LineJoin::Miter,
        });
        let _ = cr.stroke_preserve();
    }
    cr.new_path();
}

glib::wrapper! {
    /// See the module documentation.
    pub struct Shape(ObjectSubclass<imp::Shape>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl Shape {
    pub(crate) fn new() -> Self {
        glib::Object::new()
    }

    /// See [`imp::Shape::exact_size`].
    pub(crate) fn set_exact_size(&self, size: Option<(f32, f32)>) {
        if self.imp().exact_size.replace(size) != size {
            // GTK paints again by itself only for another allocation.
            self.queue_draw();
        }
    }

    pub(crate) fn set_path(&self, path: ShapePath) {
        self.imp().path.replace(Some(path));
        self.queue_draw();
    }

    pub(crate) fn set_gradient(&self, gradient: Option<LinearGradient>) {
        self.imp().gradient.replace(gradient);
        self.queue_draw();
    }

    /// What is on screen now (mid-animation, the interpolated paint).
    pub(crate) fn paint(&self) -> ShapePaint {
        self.imp().paint.get()
    }

    pub(crate) fn set_paint(&self, paint: ShapePaint) {
        if self.imp().paint.replace(paint) != paint {
            self.queue_draw();
        }
    }
}
