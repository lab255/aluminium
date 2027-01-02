//! Container builders: stacks, surfaces, spacers and scroll viewports.

use super::{Element, ElementBuilder, ElementKind, View, ViewNode};
use crate::protocol::{CornerRadii, FocusRingVisibility, Material, Prop, SurfaceRole};
use crate::style::{Align, Dim, Justify, Style};
use crate::theme::{self, Color, ColorToken, Length};
use std::rc::Rc;

// ---------------------------------------------------------------------------
// Containers

/// Vertical stack container.
pub struct Column {
    el: Box<Element>,
}

impl Column {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Box::new(Element::new(ElementKind::Column)),
        }
    }
}
element_builder!(Column);
style_methods!(Column);
container_methods!(Column);
into_view!(Column);

/// Horizontal stack container.
pub struct Row {
    el: Box<Element>,
}

impl Row {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Box::new(Element::new(ElementKind::Row)),
        }
    }
}
element_builder!(Row);
style_methods!(Row);
container_methods!(Row);
into_view!(Row);

/// A renderable native container whose children are clipped to its bounds.
pub struct Surface {
    el: Box<Element>,
}
impl Surface {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            el: Box::new(Element::new(ElementKind::Surface)),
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
    /// The border width: points, or a theme token
    /// ([`MetricToken::StrokeHairline`](crate::theme::MetricToken), …)
    /// resolved against the theme in scope and re-resolved when it changes
    /// (a `SetProp`, nothing else). The last call wins.
    pub fn border_width(mut self, v: impl Into<Length>) -> Self {
        push_length_prop(&mut self.el, v.into(), Prop::BorderWidth);
        self
    }
    /// The same radius on every corner: points, or a theme token
    /// ([`MetricToken::RadiusGroup`](crate::theme::MetricToken::RadiusGroup),
    /// a [`Radius`](crate::theme::Radius) step, …) resolved against the
    /// theme in scope and re-resolved when it changes. The last
    /// `corner_radius` or `corner_radii` call wins.
    pub fn corner_radius(mut self, v: impl Into<Length>) -> Self {
        self.el
            .clear_prop(Prop::CornerRadii(CornerRadii::default()));
        push_length_prop(&mut self.el, v.into(), Prop::CornerRadius);
        self
    }
    /// Lie behind the later siblings that overlap this surface (a
    /// background behind a block of grid cells, see
    /// [`GridItem::behind`](crate::components::layout::GridItem::behind)):
    /// `Prop::Backdrop`, and hidden from assistive technology, since a
    /// backdrop is decoration.
    pub(crate) fn backdrop(mut self) -> Self {
        self.el.push_static_prop(Prop::Backdrop(true));
        self.el.push_static_prop(Prop::AccessibilityHidden(true));
        self
    }
    /// Whether the surface has a focus ring while it has the keyboard focus:
    /// as the platform has it unless said ([`FocusRingVisibility`]). Without one
    /// ([`FocusRingVisibility::Hidden`]) show in another way where the focus is.
    /// Nothing on iPad. The last call wins.
    pub fn focus_ring(mut self, ring: FocusRingVisibility) -> Self {
        self.el.push_static_prop(Prop::FocusRing(ring));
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
        // Metrics are read when the surface mounts, from the theme in scope
        // there (an enclosing `ThemeScope`), and follow theme changes.
        let theme = Rc::new(theme::LazyTheme::default());
        match look.elevation {
            None => self = self.background(look.background),
            // A raised role floats at its elevation: the level's fill (a
            // tinted kit's) else the role's, and the level's shadow.
            Some(level) => {
                let (fill, token) = (theme.clone(), look.background);
                self.el.push_dyn_prop(
                    Prop::Background(crate::protocol::ColorValue::Rgba(
                        crate::protocol::Rgba::new(0, 0, 0, 0),
                    )),
                    Rc::new(move || {
                        let theme = fill.get();
                        let color = theme.with(|t| t.elevation.get(level).background);
                        Prop::Background(theme.resolve(color.unwrap_or(token.into())))
                    }),
                );
                let shade = theme.clone();
                self.el.push_dyn_prop(
                    Prop::Shadow(None),
                    Rc::new(move || {
                        let theme = shade.get();
                        let shadow = theme.with(|t| t.elevation.get(level).shadow);
                        Prop::Shadow(shadow.map(|s| {
                            crate::protocol::Shadow::new(
                                theme.resolve(s.color),
                                s.offset_x,
                                s.offset_y,
                                s.blur,
                            )
                        }))
                    }),
                );
            }
        }
        if look.border {
            self = self.border_color(ColorToken::Separator);
            let theme = theme.clone();
            self.el.push_dyn_prop(
                Prop::BorderWidth(1.0),
                Rc::new(move || Prop::BorderWidth(theme.get().with(|t| t.metrics.border_width))),
            );
        }
        self.el.props.retain(|p| !matches!(p, Prop::CornerRadii(_)));
        let radius = look.radius;
        self.el.push_dyn_prop(
            Prop::CornerRadius(0.0),
            Rc::new(move || {
                Prop::CornerRadius(theme.get().with(|t| {
                    let r = &t.metrics.radius;
                    match radius {
                        RoleRadius::None => 0.0,
                        RoleRadius::Medium => r.medium,
                        RoleRadius::Large => r.large,
                    }
                }))
            }),
        );
        self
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
/// Push a length prop onto `el`: static when the length is points, else
/// reactive through the theme in scope (WS-9 Phase D), so a theme switch
/// patches it with `SetProp`. Either way it overrides earlier setters.
fn push_length_prop(el: &mut Element, length: Length, make: fn(f32) -> Prop) {
    match length.as_points() {
        Some(points) => el.push_static_prop(make(points)),
        None => {
            let theme = theme::LazyTheme::default();
            el.push_dyn_prop(
                make(0.0),
                Rc::new(move || make(theme.get().with(|t| length.resolve(t)))),
            );
        }
    }
}

/// The theme's look for a surface role, on backends without native roles.
struct RoleLook {
    background: ColorToken,
    border: bool,
    radius: RoleRadius,
    /// The elevation a raised role floats at (`theme.elevation`).
    elevation: Option<theme::Elevation>,
}

#[derive(Clone, Copy)]
enum RoleRadius {
    None,
    Medium,
    Large,
}

fn role_look(role: SurfaceRole) -> RoleLook {
    use theme::Elevation;
    let look = |background, border, radius, elevation| RoleLook {
        background,
        border,
        radius,
        elevation,
    };
    match role {
        SurfaceRole::Group => look(ColorToken::GroupBackground, true, RoleRadius::Medium, None),
        SurfaceRole::Sidebar => look(ColorToken::SidebarBackground, false, RoleRadius::None, None),
        SurfaceRole::Toolbar => look(ColorToken::WindowBackground, true, RoleRadius::None, None),
        SurfaceRole::Card => look(
            ColorToken::ElevatedBackground,
            true,
            RoleRadius::Large,
            Some(Elevation::Raised),
        ),
        SurfaceRole::Banner => look(
            ColorToken::ElevatedBackground,
            true,
            RoleRadius::Medium,
            None,
        ),
        SurfaceRole::Popover => look(
            ColorToken::ElevatedBackground,
            true,
            RoleRadius::Large,
            Some(Elevation::Overlay),
        ),
    }
}

/// The fill `role` has in `theme`, for a kind that draws another over it.
pub(crate) fn role_fill(role: SurfaceRole, theme: &theme::Theme) -> Color {
    let look = role_look(role);
    look.elevation
        .and_then(|level| theme.elevation.get(level).background)
        .unwrap_or(look.background.into())
}

element_builder!(Surface);
style_methods!(Surface);
container_methods!(Surface);
into_view!(Surface);

/// Flexible or fixed empty space.
pub struct Spacer {
    el: Box<Element>,
}

impl Spacer {
    /// A spacer that expands to fill available space.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let mut el = Box::new(Element::new(ElementKind::Spacer));
        el.style.flex_grow = 1.0;
        Self { el }
    }
    /// A fixed-size spacer (both axes; only the main axis matters in stacks).
    pub fn fixed(size: f32) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Spacer));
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
    el: Box<Element>,
}

impl Scroll {
    pub fn new(content: impl Into<View>) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Scroll));
        el.style.fills = crate::style::Fills::Rest;
        el.style.align_self = Some(Align::Stretch);
        el.children.push(content.into());
        Self { el }
    }

    /// How the scroll bars show ([`ScrollBars`](crate::protocol::ScrollBars)): the platform's by default
    /// (Fluent's overlay bars on Windows, which take no room); `Classic` for
    /// a bar in a gutter of its own beside the content.
    pub fn scroll_bars(
        mut self,
        bars: impl super::IntoReactive<crate::protocol::ScrollBars>,
    ) -> Self {
        self.el.push_reactive(bars, Prop::ScrollBars);
        self
    }

    /// Whether what is in the view keeps clear of an overlay scroll bar's
    /// thumb ([`ScrollClearance`]): as far as it needs to by default.
    pub fn clearance(mut self, clearance: ScrollClearance) -> Self {
        self.el.style.semantics_mut().scroll_clearance = clearance;
        self
    }
}
/// Whether a scroll view's texts and controls keep clear of its thumb
/// where the scroll bar is an overlay ([`Scroll::clearance`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum ScrollClearance {
    /// While the content overflows, and only as far as its own trailing
    /// space falls short of what the platform's thumb needs
    /// ([`ScrollMetrics::clearance`](crate::metrics::ScrollMetrics::clearance)).
    /// The default.
    #[default]
    Auto,
    /// The content keeps the whole width, and the thumb lies over it: for
    /// content that should reach the edge (a picture, a map).
    Overlay,
}

element_builder!(Scroll);
style_methods!(Scroll);
into_view!(Scroll);
