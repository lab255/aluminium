//! Presentation primitives and pointer input: the [`Shape`] widget, the
//! surface's shadow, opacity and per-corner radii, pointer events, cursors
//! and context menus. These are what the themed tier composes controls
//! from.

use super::menu::Menu;
use super::{
    Assistive, Button, Checkbox, Divider, Element, ElementBuilder, ElementKind, Image,
    IntoReactive, NumberInput, ProgressBar, RadioGroup, Scroll, SecureInput, Select, Slider,
    Surface, Switch, Text, TextArea, TextInput,
};
use crate::protocol::{
    AccessibilityAction, AccessibilityActions, AccessibilityRange, CornerRadii, CursorKind,
    LinearGradient, PathCommand, PointerEvent, PointerMask, Prop, Shadow, ShapePath, Size, Stroke,
};
use crate::style::{Align, Dim, Style};
use crate::theme::{self, Color};
use std::rc::Rc;

/// A vector shape: a path filled and stroked, scaled to its frame. Its
/// default size is the path's view box; set `width` and `height` (or flex)
/// to scale it.
///
/// ```
/// use aluminium_core::view::{PathBuilder, Shape};
/// use aluminium_core::{Rgba, Stroke};
/// let check = Shape::new(
///     PathBuilder::new(16.0, 16.0)
///         .move_to(3.0, 8.5)
///         .line_to(6.5, 12.0)
///         .line_to(13.0, 4.5)
///         .build(),
/// )
/// .stroke(Stroke::new(Rgba::rgb(255, 255, 255), 2.0));
/// # let _ = check;
/// ```
pub struct Shape {
    el: Box<Element>,
}

impl Shape {
    pub fn new(path: ShapePath) -> Self {
        // Its natural size is the path's view box, measured by layout (so a
        // dynamic path that changes its view box resizes the shape);
        // `width` and `height` override it.
        let mut el = Box::new(Element::new(ElementKind::Shape));
        el.style.flex_shrink = 0.0;
        el.push_static_prop(Prop::Path(path));
        Self { el }
    }

    /// The path, computed reactively.
    pub fn dynamic(f: impl Fn() -> ShapePath + 'static) -> Self {
        let first = crate::reactive::untrack(&f);
        let mut shape = Self::new(first);
        shape.el.push_dyn_prop(
            Prop::Path(ShapePath::new(Size::new(1.0, 1.0), Vec::new())),
            Rc::new(move || Prop::Path(f())),
        );
        shape
    }

    /// Fill the path; any colour `Text::color` accepts. The last `fill`,
    /// `dynamic_fill` or `no_fill` call wins.
    pub fn fill(mut self, color: impl Into<Color>) -> Self {
        theme::push_color_prop(&mut self.el, color.into(), |c| Prop::Fill(Some(c)));
        self
    }

    /// Fill colour computed reactively.
    pub fn dynamic_fill<C: Into<Color>>(mut self, f: impl Fn() -> C + 'static) -> Self {
        theme::push_dynamic_color_prop(&mut self.el, f, |c| Prop::Fill(Some(c)));
        self
    }

    /// Draw no fill (the default).
    pub fn no_fill(mut self) -> Self {
        self.el.push_static_prop(Prop::Fill(None));
        self
    }

    /// Fill the path with a gradient, in place of its `fill`. A backend
    /// that draws none (`Capabilities::shape_gradients`) fills it with the
    /// gradient's middle colour.
    ///
    /// ```
    /// use aluminium_core::protocol::{GradientStop, LinearGradient};
    /// use aluminium_core::view::{PathBuilder, Shape};
    /// use aluminium_core::Rgba;
    /// // From red at the leading edge to blue at the trailing one.
    /// let bar = Shape::new(PathBuilder::rect(120.0, 8.0)).gradient(LinearGradient::new(
    ///     (0.0, 0.0),
    ///     (1.0, 0.0),
    ///     vec![
    ///         GradientStop::new(0.0, Rgba::rgb(255, 0, 0)),
    ///         GradientStop::new(1.0, Rgba::rgb(0, 0, 255)),
    ///     ],
    /// ));
    /// # let _ = bar;
    /// ```
    pub fn gradient(mut self, gradient: LinearGradient) -> Self {
        self.el.push_static_prop(Prop::Gradient(Some(gradient)));
        self
    }

    /// The gradient computed reactively; `None` shows the `fill`.
    pub fn dynamic_gradient(mut self, f: impl Fn() -> Option<LinearGradient> + 'static) -> Self {
        self.el
            .push_dyn_prop(Prop::Gradient(None), Rc::new(move || Prop::Gradient(f())));
        self
    }

    /// Outline the path.
    pub fn stroke(mut self, stroke: Stroke) -> Self {
        self.el.push_static_prop(Prop::Stroke(Some(stroke)));
        self
    }

    /// Outline computed reactively; `None` draws none.
    pub fn dynamic_stroke(mut self, f: impl Fn() -> Option<Stroke> + 'static) -> Self {
        self.el
            .push_dyn_prop(Prop::Stroke(None), Rc::new(move || Prop::Stroke(f())));
        self
    }

    /// Width in logical points; the path scales to it.
    pub fn width(mut self, w: f32) -> Self {
        self.el.style.width = Dim::Px(w);
        self
    }

    /// Height in logical points; the path scales to it.
    pub fn height(mut self, h: f32) -> Self {
        self.el.style.height = Dim::Px(h);
        self
    }

    /// Margin: points, a theme token, a `(horizontal, vertical)` pair of
    /// either, [`Edges`](crate::style::Edges) or [`Insets`](crate::theme::Insets).
    pub fn margin(mut self, e: impl Into<crate::theme::Insets>) -> Self {
        self.el.style.set_margin(e.into());
        self
    }

    /// Cross-axis self-alignment, overriding the parent's `align_items`.
    pub fn align_self(mut self, a: Align) -> Self {
        self.el.style.align_self = Some(a);
        self
    }

    /// Replace the whole layout style at once.
    pub fn style(mut self, style: Style) -> Self {
        self.el.style = style;
        self
    }

    /// Grow to fill available space along the parent's main axis.
    pub fn grow(mut self) -> Self {
        self.el.style.flex_grow = 1.0;
        self
    }

    /// Remove the shape from layout and hide it, keeping its widget. Takes
    /// a `bool`, a closure, or a signal.
    pub fn hidden(mut self, hidden: impl IntoReactive<bool>) -> Self {
        self.el.interaction.hidden = Some(hidden.into_reactive());
        self
    }

    /// The accessible name. A shape without one is decorative and is left
    /// out of the accessibility tree.
    pub fn a11y_label(mut self, label: impl IntoReactive<String>) -> Self {
        self.el.push_reactive(label, Prop::AccessibilityLabel);
        self
    }

    /// A stable identifier for UI tests. Never read aloud.
    pub fn test_id(mut self, id: impl Into<String>) -> Self {
        self.el.props.push(Prop::AccessibilityIdentifier(id.into()));
        self
    }
}

impl ElementBuilder for Shape {
    fn el_mut(&mut self) -> &mut Element {
        &mut self.el
    }
}

impl From<Shape> for super::View {
    fn from(b: Shape) -> super::View {
        super::View {
            place: None,
            node: super::ViewNode::Element(b.el),
        }
    }
}

/// Builds a [`ShapePath`] in a view box of the given size.
pub struct PathBuilder {
    view_box: Size,
    commands: Vec<PathCommand>,
}

impl PathBuilder {
    /// A path in a `width` × `height` view box (top-left origin, y-down).
    pub fn new(width: f32, height: f32) -> Self {
        Self {
            view_box: Size::new(width, height),
            commands: Vec::new(),
        }
    }

    pub fn move_to(mut self, x: f32, y: f32) -> Self {
        self.commands.push(PathCommand::MoveTo { x, y });
        self
    }

    pub fn line_to(mut self, x: f32, y: f32) -> Self {
        self.commands.push(PathCommand::LineTo { x, y });
        self
    }

    pub fn quad_to(mut self, cx: f32, cy: f32, x: f32, y: f32) -> Self {
        self.commands.push(PathCommand::QuadTo { cx, cy, x, y });
        self
    }

    pub fn cubic_to(mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) -> Self {
        self.commands.push(PathCommand::CubicTo {
            c1x,
            c1y,
            c2x,
            c2y,
            x,
            y,
        });
        self
    }

    pub fn close(mut self) -> Self {
        self.commands.push(PathCommand::Close);
        self
    }

    /// A rectangle filling the view box.
    pub fn rect(width: f32, height: f32) -> ShapePath {
        Self::new(width, height)
            .move_to(0.0, 0.0)
            .line_to(width, 0.0)
            .line_to(width, height)
            .line_to(0.0, height)
            .close()
            .build()
    }

    /// An ellipse filling the view box, as four cubic Béziers.
    pub fn ellipse(width: f32, height: f32) -> ShapePath {
        // The standard circle approximation: control points at 0.5523 of
        // the radius from each axis point.
        const K: f32 = 0.552_284_8;
        let (rx, ry) = (width / 2.0, height / 2.0);
        let (cx, cy) = (rx, ry);
        Self::new(width, height)
            .move_to(cx + rx, cy)
            .cubic_to(cx + rx, cy + K * ry, cx + K * rx, cy + ry, cx, cy + ry)
            .cubic_to(cx - K * rx, cy + ry, cx - rx, cy + K * ry, cx - rx, cy)
            .cubic_to(cx - rx, cy - K * ry, cx - K * rx, cy - ry, cx, cy - ry)
            .cubic_to(cx + K * rx, cy - ry, cx + rx, cy - K * ry, cx + rx, cy)
            .close()
            .build()
    }

    pub fn build(self) -> ShapePath {
        ShapePath::new(self.view_box, self.commands)
    }
}

impl Surface {
    /// [`context_menu`](Self::context_menu), for a menu that acts on more
    /// than the surface: a list's rows.
    pub(crate) fn context_menu_of(mut self, build: super::presentation::MenuBuild) -> Self {
        let el = self.el_mut();
        el.handlers.context_menu = Some(super::presentation::ContextMenuSource {
            build,
            owner: crate::reactive::current_scope(),
            // Known at mount.
            mounted: None,
        });
        el.push_static_prop(Prop::ContextMenu(true));
        self
    }

    /// A drop shadow behind the surface, following its corner radii.
    /// Animatable.
    pub fn shadow(mut self, shadow: Shadow) -> Self {
        self.el_mut().push_static_prop(Prop::Shadow(Some(shadow)));
        self
    }

    /// A shadow computed reactively; `None` removes it.
    pub fn dynamic_shadow(mut self, f: impl Fn() -> Option<Shadow> + 'static) -> Self {
        self.el_mut()
            .push_dyn_prop(Prop::Shadow(None), Rc::new(move || Prop::Shadow(f())));
        self
    }

    /// A different radius per corner. The last `corner_radius` or
    /// `corner_radii` call wins. Animatable.
    pub fn corner_radii(mut self, radii: CornerRadii) -> Self {
        let el = self.el_mut();
        // A token `corner_radius` is a reactive setter: clear it too.
        el.clear_prop(Prop::CornerRadius(0.0));
        el.push_static_prop(Prop::CornerRadii(radii));
        self
    }

    /// Let assistive technology read a value on this surface and set it: a
    /// drawn slider or a stepped field. `range` is read reactively, and
    /// `on_adjust` hears each value asked for, already within the range.
    /// The surface needs the `Slider` or `SpinButton` role
    /// ([`Surface::a11y_role`]), and does its own pointer and key input.
    ///
    /// Without `Capabilities::accessibility_range` the value is read only.
    pub fn a11y_range(
        mut self,
        range: impl Fn() -> AccessibilityRange + 'static,
        on_adjust: impl Fn(f64) + 'static,
    ) -> Self {
        push_a11y_range(self.el_mut(), Rc::new(range), Rc::new(on_adjust));
        self
    }

    /// Let assistive technology press or select this surface as it does a
    /// row of a native table: a drawn row ([`Surface::a11y_role`]
    /// `ListItem`), say. `actions` is what it may ask for, read reactively,
    /// and `on_action` hears what it asked for. Show what is selected with
    /// [`Surface::a11y_selected`].
    ///
    /// A surface that also has an `on_click` keeps it for the pointer; an
    /// assistive press is an `on_action` where `actions` has
    /// [`AccessibilityActions::PRESS`]. Without
    /// `Capabilities::accessibility_actions` nothing is offered.
    pub fn a11y_actions(
        mut self,
        actions: impl Fn() -> AccessibilityActions + 'static,
        on_action: impl Fn(AccessibilityAction) + 'static,
    ) -> Self {
        let el = self.el_mut();
        el.push_dynamic(Prop::AccessibilityActions, actions);
        el.handlers.hear_assistive(move |asked| match asked {
            Assistive::Act(action, _) => {
                on_action(action);
                true
            }
            _ => false,
        });
        self
    }

    /// Report pointer events with the default mask: press (down, up,
    /// cancel) and drag (moves while this surface holds the capture).
    pub fn on_pointer(self, f: impl Fn(PointerEvent) + 'static) -> Self {
        self.on_pointer_events(PointerMask::PRESS | PointerMask::DRAG, f)
    }

    /// Report the pointer events in `mask` (add [`PointerMask::HOVER`] for
    /// moves with no button pressed).
    pub fn on_pointer_events(
        mut self,
        mask: PointerMask,
        f: impl Fn(PointerEvent) + 'static,
    ) -> Self {
        let el = self.el_mut();
        el.handlers.on_pointer = Some(Rc::new(f));
        el.push_static_prop(Prop::PointerEvents(mask));
        self
    }
}

/// [`Surface::a11y_range`] on any surface's element. Where the backend has
/// no adjustable surfaces the number goes in the props a themed control
/// gives its own in, which backends read back, and its words in the help.
pub(crate) fn push_a11y_range(
    el: &mut Element,
    range: Rc<dyn Fn() -> AccessibilityRange>,
    on_adjust: Rc<dyn Fn(f64)>,
) {
    if can_adjust() {
        return push_adjustable(el, range, on_adjust);
    }
    let r = range.clone();
    el.push_dynamic(Prop::Value, move || r().value);
    let r = range.clone();
    el.push_dynamic(
        |(min, max)| Prop::Range { min, max },
        move || {
            let range = r();
            (range.min, range.max)
        },
    );
    el.push_dynamic(Prop::AccessibilityHelp, move || range().text);
}

/// Whether the backend has adjustable surfaces.
pub(crate) fn can_adjust() -> bool {
    crate::runtime::with_current_host(|host, _, _| host.capabilities().accessibility_range)
        // Built before there is a core to ask: the tree leaves the range out
        // where the backend cannot take it.
        .unwrap_or(true)
}

/// The adjustable range itself, where [`can_adjust`].
pub(crate) fn push_adjustable(
    el: &mut Element,
    range: Rc<dyn Fn() -> AccessibilityRange>,
    on_adjust: Rc<dyn Fn(f64)>,
) {
    el.push_dyn_prop(
        Prop::AccessibilityRange(None),
        Rc::new(move || Prop::AccessibilityRange(Some(Box::new(range())))),
    );
    el.handlers.hear_assistive(move |asked| match asked {
        Assistive::Adjust(value) => {
            on_adjust(value);
            true
        }
        _ => false,
    });
}

impl Shape {
    /// Report pointer events with the default mask (press and drag).
    pub fn on_pointer(self, f: impl Fn(PointerEvent) + 'static) -> Self {
        self.on_pointer_events(PointerMask::PRESS | PointerMask::DRAG, f)
    }

    /// Report the pointer events in `mask`.
    pub fn on_pointer_events(
        mut self,
        mask: PointerMask,
        f: impl Fn(PointerEvent) + 'static,
    ) -> Self {
        self.el.handlers.on_pointer = Some(Rc::new(f));
        self.el.push_static_prop(Prop::PointerEvents(mask));
        self
    }
}

/// `.opacity(..)` for surfaces and shapes.
macro_rules! opacity_methods {
    ($($ty:ident),* $(,)?) => {$(
        impl $ty {
            /// Opacity from 0.0 to 1.0 (clamped), applied to the widget and
            /// its content as one group. Takes an `f32`, a closure or a
            /// signal. Animatable.
            pub fn opacity(mut self, opacity: impl IntoReactive<f32>) -> Self {
                self.el_mut().push_reactive(opacity, |o| Prop::Opacity(clamp_opacity(o)));
                self
            }
        }
    )*};
}

opacity_methods!(Surface, Shape);

/// A valid opacity: finite and within `0..=1` (NaN becomes 1).
fn clamp_opacity(opacity: f32) -> f32 {
    if opacity.is_nan() {
        1.0
    } else {
        opacity.clamp(0.0, 1.0)
    }
}

/// `.cursor(..)` and `.context_menu(..)` for every native widget builder.
macro_rules! pointer_methods {
    ($($ty:ident),* $(,)?) => {$(
        impl $ty {
            /// The pointer's appearance while it is over this widget.
            pub fn cursor(mut self, cursor: CursorKind) -> Self {
                self.el_mut().push_static_prop(Prop::Cursor(cursor));
                self
            }

            /// A context menu, built when the user asks for it (secondary
            /// click, Control-click on macOS, the Menu key). An empty menu
            /// shows nothing. Text inputs and text areas keep the
            /// platform's editing menu instead.
            pub fn context_menu(mut self, menu: impl Fn() -> Menu + 'static) -> Self {
                let el = self.el_mut();
                // The menu's scope will live inside the scope building this
                // widget, so it goes when the widget does.
                el.handlers.context_menu = Some(super::presentation::ContextMenuSource {
                    build: super::presentation::menu_of_widget(menu),
                    owner: crate::reactive::current_scope(),
                    // Known at mount.
                    mounted: None,
                });
                el.push_static_prop(Prop::ContextMenu(true));
                self
            }
        }
    )*};
}

pointer_methods!(
    Text,
    Button,
    TextInput,
    SecureInput,
    Checkbox,
    Slider,
    TextArea,
    Image,
    ProgressBar,
    Select,
    Switch,
    RadioGroup,
    NumberInput,
    Divider,
    Surface,
    Scroll,
    Shape,
);
