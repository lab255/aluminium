//! Container builders: stacks, surfaces, spacers and scroll viewports.

use super::{Element, ElementBuilder, ElementKind, View, ViewNode};
use crate::protocol::{Material, Prop, SurfaceRole};
use crate::style::{Align, Dim, Justify, Style};
use crate::theme::{self, Color, ColorToken};
use std::rc::Rc;

// ---------------------------------------------------------------------------
// Containers

/// Vertical stack container.
pub struct Column {
    el: Element,
}

impl Column {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::Column),
        }
    }
}
element_builder!(Column);
style_methods!(Column);
container_methods!(Column);
into_view!(Column);

/// Horizontal stack container.
pub struct Row {
    el: Element,
}

impl Row {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::Row),
        }
    }
}
element_builder!(Row);
style_methods!(Row);
container_methods!(Row);
into_view!(Row);

/// A renderable native container whose children are clipped to its bounds.
pub struct Surface {
    el: Element,
}
impl Surface {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Element::new(ElementKind::Surface),
        }
    }
    /// Background colour; any colour `Text::color` accepts. The last
    /// `background` or `dynamic_background` call wins.
    pub fn background(mut self, v: impl Into<Color>) -> Self {
        theme::push_color_prop(&mut self.el, v.into(), Prop::Background);
        self
    }
    #[deprecated(note = "renamed to `dynamic_background`")]
    pub fn background_dynamic<C: Into<Color>>(self, f: impl Fn() -> C + 'static) -> Self {
        self.dynamic_background(f)
    }
    /// Background colour computed reactively; any colour `Text::color`
    /// accepts. The last `background` or `dynamic_background` call wins.
    pub fn dynamic_background<C: Into<Color>>(mut self, f: impl Fn() -> C + 'static) -> Self {
        theme::push_dynamic_color_prop(&mut self.el, f, Prop::Background);
        self
    }
    /// Border colour; any colour `Text::color` accepts. The last call wins.
    pub fn border_color(mut self, v: impl Into<Color>) -> Self {
        theme::push_color_prop(&mut self.el, v.into(), Prop::BorderColor);
        self
    }
    pub fn border_width(mut self, v: f32) -> Self {
        self.el.push_static_prop(Prop::BorderWidth(v));
        self
    }
    /// The same radius on every corner. The last `corner_radius` or
    /// `corner_radii` call wins.
    pub fn corner_radius(mut self, v: f32) -> Self {
        self.el.props.retain(|p| !matches!(p, Prop::CornerRadii(_)));
        self.el.push_static_prop(Prop::CornerRadius(v));
        self
    }
    /// What the surface is: a group box, sidebar, toolbar, card, banner or
    /// popover. A backend with
    /// [`Capabilities::surface_roles`](crate::Capabilities::surface_roles)
    /// paints the platform's own background, border and radius for the
    /// role; on others the surface gets the theme's (its background,
    /// border and corner radius props), which later `background`,
    /// `border_color`, `border_width` and `corner_radius` calls override.
    pub fn role(mut self, role: SurfaceRole) -> Self {
        if super::chrome::supports(|c| c.surface_roles, "surface_roles", "a surface role") {
            self.el.push_static_prop(Prop::SurfaceRole(Some(role)));
            return self;
        }
        let look = role_look(role);
        let (radius, border) = crate::runtime::with_current_host(|_, _, _| ())
            .map(|_| {
                crate::theme::use_theme().with(|t| {
                    let r = &t.metrics.radius;
                    let radius = match look.radius {
                        RoleRadius::None => 0.0,
                        RoleRadius::Medium => r.medium,
                        RoleRadius::Large => r.large,
                    };
                    (radius, t.metrics.border_width)
                })
            })
            .unwrap_or((look.radius.default_points(), 1.0));
        self = self.background(look.background);
        if look.border {
            self = self
                .border_color(ColorToken::Separator)
                .border_width(border);
        }
        self.corner_radius(radius)
    }
    pub fn material(mut self, v: Option<Material>) -> Self {
        self.el.push_static_prop(Prop::Material(v));
        self
    }
    pub fn on_click(mut self, f: impl Fn() + 'static) -> Self {
        self.el.handlers.on_click = Some(Rc::new(f));
        self
    }
    pub fn on_hover(mut self, f: impl Fn(bool) + 'static) -> Self {
        self.el.handlers.on_hover = Some(Rc::new(f));
        self
    }
}
/// The theme's look for a surface role, on backends without native roles.
struct RoleLook {
    background: ColorToken,
    border: bool,
    radius: RoleRadius,
}

#[derive(Clone, Copy)]
enum RoleRadius {
    None,
    Medium,
    Large,
}

impl RoleRadius {
    /// The default theme's radii, for a surface built outside a core.
    fn default_points(self) -> f32 {
        match self {
            RoleRadius::None => 0.0,
            RoleRadius::Medium => 8.0,
            RoleRadius::Large => 12.0,
        }
    }
}

fn role_look(role: SurfaceRole) -> RoleLook {
    let look = |background, border, radius| RoleLook {
        background,
        border,
        radius,
    };
    match role {
        SurfaceRole::Group => look(ColorToken::ControlBackground, true, RoleRadius::Medium),
        SurfaceRole::Sidebar => look(ColorToken::ControlBackground, false, RoleRadius::None),
        SurfaceRole::Toolbar => look(ColorToken::WindowBackground, true, RoleRadius::None),
        SurfaceRole::Card => look(ColorToken::ElevatedBackground, true, RoleRadius::Large),
        SurfaceRole::Banner => look(ColorToken::ElevatedBackground, true, RoleRadius::Medium),
        SurfaceRole::Popover => look(ColorToken::ElevatedBackground, true, RoleRadius::Large),
    }
}

element_builder!(Surface);
style_methods!(Surface);
container_methods!(Surface);
into_view!(Surface);

/// Flexible or fixed empty space.
pub struct Spacer {
    el: Element,
}

impl Spacer {
    /// A spacer that expands to fill available space.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let mut el = Element::new(ElementKind::Spacer);
        el.style.flex_grow = 1.0;
        Self { el }
    }
    /// A fixed-size spacer (both axes; only the main axis matters in stacks).
    pub fn fixed(size: f32) -> Self {
        let mut el = Element::new(ElementKind::Spacer);
        el.style.width = Dim::Px(size);
        el.style.height = Dim::Px(size);
        el.style.flex_shrink = 0.0;
        Self { el }
    }
}
element_builder!(Spacer);
into_view!(Spacer);

/// Vertical scrolling viewport around a single content view.
pub struct Scroll {
    el: Element,
}

impl Scroll {
    pub fn new(content: impl Into<View>) -> Self {
        let mut el = Element::new(ElementKind::Scroll);
        el.style.flex_grow = 1.0;
        el.style.align_self = Some(Align::Stretch);
        el.children.push(content.into());
        Self { el }
    }
}
element_builder!(Scroll);
style_methods!(Scroll);
into_view!(Scroll);
