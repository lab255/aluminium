//! Semantic icons: [`icon`] shows an [`Icon`] as the platform's own image
//! when the backend declares
//! [`Capabilities::icons`](crate::Capabilities::icons) (SF Symbols, the
//! Adwaita icon theme, Segoe Fluent Icons), and otherwise as a bundled
//! stroke drawing (Lucide, ISC licensed) on a [`Shape`].

// Generated data: coordinates are plain numbers, and `C` is the cubic.
#[allow(clippy::enum_variant_names, clippy::approx_constant)]
mod data;

use super::{Element, ElementBuilder, ElementKind, IntoReactive, Shape, View};
use crate::protocol::{
    Icon, LineCap, LineJoin, PathCommand, Prop, ShapePath, Size, Stroke, SystemColor,
};
use crate::style::Dim;
use crate::theme::{Color, LazyTheme};
use std::rc::Rc;

/// The side of the bundled drawings' square view box.
const VIEW_BOX: f32 = 24.0;
/// The bundled drawings' stroke width in the view box.
const STROKE: f32 = 2.0;

/// The bundled drawing of `icon` as a path in a 24 × 24 view box, to be
/// stroked (width 2 at 24 points, round caps and joins), never filled.
pub fn fallback_path(icon: Icon) -> ShapePath {
    let commands =
        data::commands(icon.name()).unwrap_or_else(|| panic!("no bundled drawing for {icon:?}"));
    let commands = commands
        .iter()
        .map(|c| match *c {
            data::C::M(x, y) => PathCommand::MoveTo { x, y },
            data::C::L(x, y) => PathCommand::LineTo { x, y },
            data::C::C(c1x, c1y, c2x, c2y, x, y) => PathCommand::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            },
            data::C::Z => PathCommand::Close,
        })
        .collect();
    ShapePath::new(Size::new(VIEW_BOX, VIEW_BOX), commands)
}

/// An icon at `size` points (16 by default), in the label colour.
///
/// ```
/// use aluminium_core::view::icon;
/// use aluminium_core::Icon;
/// let trash = icon(Icon::Delete).size(20.0).a11y_label("Delete");
/// # let _ = trash;
/// ```
pub fn icon(icon: Icon) -> IconView {
    IconView {
        icon,
        size: 16.0,
        color: Color::System(SystemColor::Label),
        label: None,
        test_id: None,
    }
}

/// An icon being built; see [`icon`]. Becomes a [`View`] where it is used.
pub struct IconView {
    icon: Icon,
    size: f32,
    color: Color,
    label: Option<super::Reactive<String>>,
    test_id: Option<String>,
}

impl IconView {
    /// Width and height in logical points.
    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    /// The icon's colour; any colour `Text::color` accepts.
    pub fn color(mut self, color: impl Into<Color>) -> Self {
        self.color = color.into();
        self
    }

    /// The accessible name. An icon without one is decorative.
    pub fn a11y_label(mut self, label: impl IntoReactive<String>) -> Self {
        self.label = Some(label.into_reactive());
        self
    }

    /// A stable identifier for UI tests.
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.test_id = Some(id.into());
        self
    }

    fn native(self) -> View {
        let mut el = Element::new(ElementKind::Image);
        el.style.width = Dim::Px(self.size);
        el.style.height = Dim::Px(self.size);
        el.style.flex_shrink = 0.0;
        el.push_static_prop(Prop::Icon(Some(self.icon)));
        crate::theme::push_color_prop(&mut el, self.color, Prop::ImageTint);
        finish(el, self.label, self.test_id)
    }

    fn drawn(self) -> View {
        let width = STROKE * self.size / VIEW_BOX;
        let stroke = move |color| {
            Stroke::new(color, width)
                .cap(LineCap::Round)
                .join(LineJoin::Round)
        };
        let mut shape = Shape::new(fallback_path(self.icon))
            .width(self.size)
            .height(self.size)
            .no_fill();
        let el = shape.el_mut();
        match self.color.as_static() {
            Some(color) => el.push_static_prop(Prop::Stroke(Some(stroke(color)))),
            None => {
                let theme = LazyTheme::default();
                let color = self.color;
                el.push_dyn_prop(
                    Prop::Stroke(None),
                    Rc::new(move || Prop::Stroke(Some(stroke(theme.get().resolve(color))))),
                );
            }
        }
        let el = std::mem::replace(el, Element::new(ElementKind::Shape));
        finish(el, self.label, self.test_id)
    }
}

fn finish(
    mut el: Element,
    label: Option<super::Reactive<String>>,
    test_id: Option<String>,
) -> View {
    if let Some(label) = label {
        el.push_reactive(label, Prop::AccessibilityLabel);
    }
    if let Some(id) = test_id {
        el.props.push(Prop::AccessibilityIdentifier(id));
    }
    View {
        place: None,
        node: super::ViewNode::Element(Box::new(el)),
    }
}

impl From<IconView> for View {
    fn from(icon: IconView) -> View {
        let native = crate::runtime::with_current_host(|host, _, _| host.capabilities().icons)
            .unwrap_or(false);
        if native {
            icon.native()
        } else {
            icon.drawn()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_has_a_bundled_drawing() {
        for icon in Icon::ALL {
            let path = fallback_path(*icon);
            path.validate()
                .unwrap_or_else(|e| panic!("{icon:?}'s drawing is invalid: {e}"));
            assert!(
                path.commands.len() >= 2,
                "{icon:?}'s drawing has no strokes"
            );
            for command in &path.commands {
                let points: &[(f32, f32)] = match *command {
                    PathCommand::MoveTo { x, y } | PathCommand::LineTo { x, y } => &[(x, y)],
                    PathCommand::CubicTo { x, y, .. } => &[(x, y)],
                    _ => &[],
                };
                for &(x, y) in points {
                    assert!(
                        (-0.5..=24.5).contains(&x) && (-0.5..=24.5).contains(&y),
                        "{icon:?} draws outside its view box at ({x}, {y})"
                    );
                }
            }
        }
    }
}
