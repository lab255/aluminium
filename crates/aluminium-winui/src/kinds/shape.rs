//! `Shape`: XAML's own path, in a panel of ours that has the widget's frame.
//! It cuts the path there, and the whole of it takes the pointer: XAML's path
//! would take it on its ink only.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use aluminium_core::protocol::{
    AccessibilityRole, ColorValue, CursorKind, LineCap, LineJoin, LinearGradient, Prop, Rgba,
    Stroke, WidgetId,
};
use windows_core::Interface;

use super::outline::{path_data, stops};
use super::pointer::Pointer;
use super::surface::brush;
use super::{Control, Made, Read, Tell};
use crate::bindings::*;
use crate::xaml::fade::Fading;
use crate::xaml::panel::{self, Parts};
use crate::xaml::usable::Usable;
use crate::xaml::Result;

pub struct Shape {
    // Before the element it listens to.
    pointer: Rc<Pointer>,
    panel: Panel,
    look: Rc<Look>,
    fading: Rc<Fading>,
    has_cursor: Cell<bool>,
    has_tooltip: Cell<bool>,
}

struct Look {
    usable: Usable,
    /// Its line lies over its fill: the two fade as one.
    /// Weak: it has the panel, which has this.
    fading: RefCell<Weak<Fading>>,
    /// Nothing before the core gives a path.
    path: RefCell<Option<Path>>,
    /// From the view box to the frame. Of the path's points, not of what is
    /// drawn: the line keeps its width.
    scale: ScaleTransform,
    frame: RectangleGeometry,
    view_box: Cell<(f32, f32)>,
    size: Cell<(f32, f32)>,
    fill: Cell<Option<Rgba>>,
    gradient: RefCell<Option<Gradient>>,
    stroke: Cell<Option<(Stroke, Rgba)>>,
}

/// A gradient over the frame: its ends move with the size.
#[derive(Clone)]
struct Gradient {
    brush: LinearGradientBrush,
    from: (f32, f32),
    to: (f32, f32),
}

/// It tells of the pointer.
pub fn make(id: WidgetId, tell: Tell) -> Result<Made<Shape>> {
    let look = Rc::new(Look {
        usable: tell.usable(),
        fading: RefCell::default(),
        path: RefCell::default(),
        scale: ScaleTransform::new()?,
        frame: RectangleGeometry::new()?,
        view_box: Cell::new((1.0, 1.0)),
        size: Cell::default(),
        fill: Cell::default(),
        gradient: RefCell::default(),
        stroke: Cell::default(),
    });
    let panel = panel::make(look.clone())?;
    let fading = Rc::new(Fading::new(panel.clone()));
    *look.fading.borrow_mut() = Rc::downgrade(&fading);
    panel.cast::<IUIElement>()?.SetClip(&look.frame)?;
    let on = Rc::downgrade(&look);
    let is_on = move |(x, y): (f32, f32)| {
        on.upgrade().is_some_and(|look| {
            let (w, h) = look.size.get();
            x >= 0.0 && y >= 0.0 && x < w && y < h
        })
    };
    let pointer = Pointer::new(panel.cast()?, id, tell, Box::new(is_on));
    Ok(Made {
        events: Vec::new(),
        kind: Rc::new(Shape {
            pointer,
            panel,
            look,
            fading,
            has_cursor: Cell::default(),
            has_tooltip: Cell::default(),
        }),
    })
}

impl Control for Shape {
    fn element(&self) -> Result<UIElement> {
        self.panel.cast()
    }

    fn set(&self, prop: Prop) -> Result<Option<Prop>> {
        let look = &self.look;
        match prop {
            Prop::Path(path) => {
                let size = path.view_box;
                look.view_box.set((size.width, size.height));
                self.show_path(&path_data(&path))?;
            }
            Prop::Fill(None) => {
                look.fill.set(None);
                look.paint()?;
            }
            Prop::Fill(Some(ColorValue::Rgba(color))) => {
                look.fill.set(Some(color));
                look.paint()?;
            }
            Prop::Gradient(gradient) => {
                let gradient = gradient.map(|g| Gradient::new(&g)).transpose()?;
                look.gradient.replace(gradient);
                look.paint()?;
            }
            Prop::Stroke(None) => {
                look.stroke.set(None);
                look.paint()?;
            }
            Prop::Stroke(Some(stroke)) => {
                let ColorValue::Rgba(color) = stroke.color else {
                    return Ok(Some(Prop::Stroke(Some(stroke))));
                };
                look.stroke.set(Some((stroke, color)));
                look.paint()?;
            }
            Prop::Opacity(opacity) => self.fading.set(opacity)?,
            Prop::Enabled(on) => self.pointer.set_enabled(on),
            Prop::PointerEvents(mask) => {
                self.pointer.set_mask(mask)?;
                self.show_face()?;
            }
            // Shown by the content, where the pointer is on the shape.
            Prop::Cursor(kind) => {
                self.has_cursor.set(kind != CursorKind::Default);
                self.show_face()?;
            }
            Prop::Tooltip(text) => {
                self.has_tooltip.set(!text.is_empty());
                self.show_face()?;
            }
            other => return Ok(Some(other)),
        }
        Ok(None)
    }

    fn read(&self) -> Result<Read> {
        Ok(Read::default())
    }

    fn pointer(&self) -> Option<&Pointer> {
        Some(&self.pointer)
    }

    fn cancel(&self, hidden: bool) {
        self.pointer.cancel(hidden);
    }
}

impl Shape {
    /// Whether the pointer is on it.
    fn show_face(&self) -> Result<()> {
        let wanted = self.pointer.is_wanted() || self.has_cursor.get() || self.has_tooltip.get();
        // A clear brush, not none: the pointer goes through none.
        let clear = match wanted {
            true => Some(brush(Rgba::new(0, 0, 0, 0))?),
            false => None,
        };
        self.panel.cast::<IPanel>()?.SetBackground(clear.as_ref())
    }

    /// XAML reads a path from its text: one call for the whole of it, where
    /// its objects would be one for each point.
    fn show_path(&self, data: &str) -> Result<()> {
        const XMLNS: &str = "http://schemas.microsoft.com/winfx/2006/xaml/presentation";
        let path: Path = XamlReader::Load(&format!(
            r#"<Path xmlns="{XMLNS}" IsHitTestVisible="False" StrokeMiterLimit="10" Data="{data}"/>"#
        ))?
        .cast()?;
        path.cast::<IPath>()?
            .Data()?
            .cast::<IGeometry>()?
            .SetTransform(&self.look.scale.cast::<Transform>()?)?;
        *self.look.path.borrow_mut() = Some(path.clone());
        self.look.paint()?;
        self.look.fit()?;
        self.fading.show(&path.cast()?)
    }
}

impl Look {
    fn paint(&self) -> Result<()> {
        let path = self.path.borrow().clone();
        let Some(path) = path else {
            return Ok(());
        };
        let shape = path.cast::<IShape>()?;
        let gradient = self.gradient.borrow().clone();
        let fill = match (gradient, self.fill.get()) {
            (Some(gradient), _) => {
                gradient.fit(self.size.get())?;
                Some(gradient.brush.cast::<Brush>()?)
            }
            (None, Some(color)) => Some(brush(color)?),
            (None, None) => None,
        };
        shape.SetFill(fill.as_ref())?;
        let Some((stroke, color)) = self.stroke.get() else {
            return shape.SetStroke(None);
        };
        shape.SetStroke(&brush(color)?)?;
        shape.SetStrokeThickness(stroke.width.into())?;
        let cap = match stroke.cap {
            LineCap::Round => PenLineCap::Round,
            LineCap::Square => PenLineCap::Square,
            _ => PenLineCap::Flat,
        };
        shape.SetStrokeStartLineCap(cap)?;
        shape.SetStrokeEndLineCap(cap)?;
        shape.SetStrokeLineJoin(match stroke.join {
            LineJoin::Round => PenLineJoin::Round,
            LineJoin::Bevel => PenLineJoin::Bevel,
            _ => PenLineJoin::Miter,
        })
    }

    fn fit(&self) -> Result<()> {
        let ((w, h), (across, down)) = (self.size.get(), self.view_box.get());
        let scale = self.scale.cast::<IScaleTransform>()?;
        scale.SetScaleX(f64::from(w) / f64::from(across))?;
        scale.SetScaleY(f64::from(h) / f64::from(down))
    }
}

impl Gradient {
    fn new(gradient: &LinearGradient) -> Result<Self> {
        let brush = LinearGradientBrush::new()?;
        let own = brush.cast::<IGradientBrush>()?;
        // In points of the frame, not of what the path covers.
        own.SetMappingMode(BrushMappingMode::Absolute)?;
        let list = own.GradientStops()?;
        // Both ends in one place make no line: it is one colour then.
        let stops = match gradient.solid() {
            Some(color) => vec![(0.0, color), (1.0, color)],
            None => stops(gradient),
        };
        for (at, Rgba { r, g, b, a }) in stops {
            let stop = GradientStop::new()?;
            let own = stop.cast::<IGradientStop>()?;
            own.SetOffset(at.into())?;
            own.SetColor(Color { a, r, g, b })?;
            list.Append(&stop)?;
        }
        Ok(Self {
            brush,
            from: gradient.from,
            to: gradient.to,
        })
    }

    fn fit(&self, (w, h): (f32, f32)) -> Result<()> {
        let at = |(x, y): (f32, f32)| Point { x: x * w, y: y * h };
        let line = self.brush.cast::<ILinearGradientBrush>()?;
        line.SetStartPoint(at(self.from))?;
        line.SetEndPoint(at(self.to))
    }
}

impl Parts for Look {
    fn arrange(&self, panel: &UIElementCollection, size: Size) -> Result<()> {
        let whole = Rect {
            x: 0.0,
            y: 0.0,
            width: size.width,
            height: size.height,
        };
        self.size.set((size.width, size.height));
        self.frame.cast::<IRectangleGeometry>()?.SetRect(whole)?;
        self.fit()?;
        let gradient = self.gradient.borrow().clone();
        if let Some(gradient) = gradient {
            gradient.fit(self.size.get())?;
        }
        for part in &**panel {
            part.cast::<IUIElement>()?.Arrange(whole)?;
        }
        let fading = self.fading.borrow().upgrade();
        match fading {
            Some(fading) => fading.resize(self.size.get()),
            None => Ok(()),
        }
    }

    fn role(&self) -> AccessibilityRole {
        AccessibilityRole::Image
    }

    /// Without a name it is there for the looks.
    fn is_exposed(&self, name: &str) -> bool {
        !name.is_empty()
    }

    fn is_pressable(&self) -> bool {
        false
    }

    fn is_enabled(&self) -> bool {
        (self.usable)()
    }

    fn press(&self) {}
}
