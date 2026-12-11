//! The theme's non-colour, non-type token groups: metrics, motion,
//! component styles, and the native/themed tier choice.

use super::color::Color;
use crate::protocol::ControlSize;
use crate::style::Edges;
use std::time::Duration;

/// Which rendering tier a control uses (see the design review, §3.1).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
pub enum ControlStyle {
    /// Native or themed per platform and kind, by whether the native control
    /// meets the quality bar.
    #[default]
    Auto,
    /// Always the platform's own control.
    Native,
    /// Always the themed composition, identical on every platform.
    Themed,
}

/// The theme's spacing scale, in logical points.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct Spacing {
    pub xxs: f32,
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub xxl: f32,
}

/// Corner radii, in logical points.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct Radii {
    pub small: f32,
    pub medium: f32,
    pub large: f32,
}

/// Sizes the themed tier draws with. Native controls are sized from
/// [`PlatformMetrics`](crate::metrics::PlatformMetrics) instead.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct ThemeMetrics {
    pub spacing: Spacing,
    pub radius: Radii,
    /// Hairline border width.
    pub border_width: f32,
    /// Control height for [`ControlSize::Small`].
    pub control_height_small: f32,
    /// Control height for [`ControlSize::Regular`].
    pub control_height_regular: f32,
    /// Control height for [`ControlSize::Large`].
    pub control_height_large: f32,
    pub focus_ring_width: f32,
    /// Gap between a control's edge and its focus ring (negative insets it).
    pub focus_ring_offset: f32,
}

impl ThemeMetrics {
    /// The themed control height for `size`.
    pub fn control_height(&self, size: ControlSize) -> f32 {
        match size {
            ControlSize::Small => self.control_height_small,
            ControlSize::Large => self.control_height_large,
            _ => self.control_height_regular,
        }
    }
}

/// A named value in [`ThemeMetrics`], so a component style can refer to the
/// theme's metrics instead of copying them (see [`Length`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum MetricToken {
    SpacingXxs,
    SpacingXs,
    SpacingSm,
    SpacingMd,
    SpacingLg,
    SpacingXl,
    SpacingXxl,
    RadiusSmall,
    RadiusMedium,
    RadiusLarge,
    BorderWidth,
    ControlHeightSmall,
    ControlHeightRegular,
    ControlHeightLarge,
    FocusRingWidth,
    FocusRingOffset,
}

impl MetricToken {
    /// This metric scaled by `factor` (a pill radius is half a height).
    pub const fn times(self, factor: f32) -> Length {
        Length::Metric(self, factor)
    }
}

impl ThemeMetrics {
    /// The value of `token`, in logical points.
    pub fn get(&self, token: MetricToken) -> f32 {
        use MetricToken as M;
        match token {
            M::SpacingXxs => self.spacing.xxs,
            M::SpacingXs => self.spacing.xs,
            M::SpacingSm => self.spacing.sm,
            M::SpacingMd => self.spacing.md,
            M::SpacingLg => self.spacing.lg,
            M::SpacingXl => self.spacing.xl,
            M::SpacingXxl => self.spacing.xxl,
            M::RadiusSmall => self.radius.small,
            M::RadiusMedium => self.radius.medium,
            M::RadiusLarge => self.radius.large,
            M::BorderWidth => self.border_width,
            M::ControlHeightSmall => self.control_height_small,
            M::ControlHeightRegular => self.control_height_regular,
            M::ControlHeightLarge => self.control_height_large,
            M::FocusRingWidth => self.focus_ring_width,
            M::FocusRingOffset => self.focus_ring_offset,
        }
    }
}

/// A length in a component style: fixed points, or a [`MetricToken`]
/// (times a factor) read from the theme's metrics when the style is
/// resolved, so editing `theme.metrics` carries through to every style that
/// refers to it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Length {
    Points(f32),
    Metric(MetricToken, f32),
}

impl Length {
    /// The length in logical points under `metrics`.
    pub fn resolve(self, metrics: &ThemeMetrics) -> f32 {
        match self {
            Length::Points(points) => points,
            Length::Metric(token, factor) => metrics.get(token) * factor,
        }
    }
}

impl From<f32> for Length {
    fn from(points: f32) -> Self {
        Length::Points(points)
    }
}

impl From<MetricToken> for Length {
    fn from(token: MetricToken) -> Self {
        Length::Metric(token, 1.0)
    }
}

/// Per-edge [`Length`]s: [`Edges`] whose values may refer to the theme's
/// metrics.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Insets {
    pub left: Length,
    pub top: Length,
    pub right: Length,
    pub bottom: Length,
}

impl Insets {
    pub fn all(v: impl Into<Length>) -> Self {
        let v = v.into();
        Self::symmetric(v, v)
    }

    pub fn symmetric(horizontal: impl Into<Length>, vertical: impl Into<Length>) -> Self {
        let (h, v) = (horizontal.into(), vertical.into());
        Self {
            left: h,
            top: v,
            right: h,
            bottom: v,
        }
    }

    /// The insets in logical points under `metrics`.
    pub fn resolve(self, metrics: &ThemeMetrics) -> Edges {
        Edges {
            left: self.left.resolve(metrics),
            top: self.top.resolve(metrics),
            right: self.right.resolve(metrics),
            bottom: self.bottom.resolve(metrics),
        }
    }
}

impl From<Edges> for Insets {
    fn from(e: Edges) -> Self {
        Self {
            left: e.left.into(),
            top: e.top.into(),
            right: e.right.into(),
            bottom: e.bottom.into(),
        }
    }
}

impl From<f32> for Insets {
    fn from(v: f32) -> Self {
        Insets::all(v)
    }
}

impl From<MetricToken> for Insets {
    fn from(token: MetricToken) -> Self {
        Insets::all(token)
    }
}

impl<H: Into<Length>, V: Into<Length>> From<(H, V)> for Insets {
    /// (horizontal, vertical)
    fn from((h, v): (H, V)) -> Self {
        Insets::symmetric(h, v)
    }
}

/// An easing curve.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    /// A CSS-style cubic Bézier through (0,0), (x1,y1), (x2,y2), (1,1).
    CubicBezier(f32, f32, f32, f32),
}

/// Animation timing.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct Motion {
    /// Micro-interactions: hover and press feedback.
    pub short: Duration,
    /// Most state transitions.
    pub medium: Duration,
    /// Larger movements: panels, sheets.
    pub long: Duration,
    pub easing: Easing,
}

impl Motion {
    /// The timing to animate with: unchanged, or every duration collapsed to
    /// zero when the user asked for reduced motion.
    pub fn effective(&self, reduce_motion: bool) -> Motion {
        if reduce_motion {
            Motion {
                short: Duration::ZERO,
                medium: Duration::ZERO,
                long: Duration::ZERO,
                ..*self
            }
        } else {
            *self
        }
    }
}

/// A drop shadow.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct Shadow {
    pub color: Color,
    pub offset_x: f32,
    pub offset_y: f32,
    pub blur: f32,
}

impl Shadow {
    pub const fn new(color: Color, offset_x: f32, offset_y: f32, blur: f32) -> Self {
        Self {
            color,
            offset_x,
            offset_y,
            blur,
        }
    }
}

/// The interaction state a themed control is drawn in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum ControlState {
    Rest,
    Hover,
    Pressed,
    Focused,
    Disabled,
    Selected,
}

/// How a themed control looks in one state. `None` fields inherit from the
/// rest state (see [`ComponentStyle::resolve`]). Colours and lengths may be
/// tokens; resolve them against the theme where the style is used
/// ([`Theme::resolve`](super::Theme::resolve), [`Length::resolve`],
/// [`Insets::resolve`]), so later edits to the theme carry through.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct StateStyle {
    pub background: Option<Color>,
    pub foreground: Option<Color>,
    pub border: Option<Color>,
    pub border_width: Option<Length>,
    pub radius: Option<Length>,
    pub padding: Option<Insets>,
    pub shadow: Option<Shadow>,
}

impl StateStyle {
    /// Fields of `self`, falling back to `base` where `self` has none.
    pub fn or(self, base: StateStyle) -> StateStyle {
        StateStyle {
            background: self.background.or(base.background),
            foreground: self.foreground.or(base.foreground),
            border: self.border.or(base.border),
            border_width: self.border_width.or(base.border_width),
            radius: self.radius.or(base.radius),
            padding: self.padding.or(base.padding),
            shadow: self.shadow.or(base.shadow),
        }
    }

    pub fn background(mut self, color: impl Into<Color>) -> Self {
        self.background = Some(color.into());
        self
    }
    pub fn foreground(mut self, color: impl Into<Color>) -> Self {
        self.foreground = Some(color.into());
        self
    }
    /// Border colour and width: points or a [`MetricToken`].
    pub fn border(mut self, color: impl Into<Color>, width: impl Into<Length>) -> Self {
        self.border = Some(color.into());
        self.border_width = Some(width.into());
        self
    }
    /// Corner radius: points or a [`MetricToken`].
    pub fn radius(mut self, radius: impl Into<Length>) -> Self {
        self.radius = Some(radius.into());
        self
    }
    /// Padding: points, a [`MetricToken`], `(horizontal, vertical)` of
    /// either, or [`Edges`].
    pub fn padding(mut self, padding: impl Into<Insets>) -> Self {
        self.padding = Some(padding.into());
        self
    }
    pub fn shadow(mut self, shadow: Shadow) -> Self {
        self.shadow = Some(shadow);
        self
    }
}

/// A themed control's style in every state.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct ComponentStyle {
    pub rest: StateStyle,
    pub hover: StateStyle,
    pub pressed: StateStyle,
    pub focused: StateStyle,
    pub disabled: StateStyle,
    pub selected: StateStyle,
}

impl ComponentStyle {
    /// A style with only a rest state.
    pub fn new(rest: StateStyle) -> Self {
        Self {
            rest,
            ..Self::default()
        }
    }

    /// The effective style in `state`: that state's fields over the rest
    /// state's.
    pub fn resolve(&self, state: ControlState) -> StateStyle {
        let overlay = match state {
            ControlState::Hover => self.hover,
            ControlState::Pressed => self.pressed,
            ControlState::Focused => self.focused,
            ControlState::Disabled => self.disabled,
            ControlState::Selected => self.selected,
            _ => return self.rest,
        };
        overlay.or(self.rest)
    }
}

/// Button styles, one per visual variant.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct ButtonStyles {
    pub bordered: ComponentStyle,
    pub prominent: ComponentStyle,
    pub plain: ComponentStyle,
    pub link: ComponentStyle,
}

/// Per-control style tables for the themed tier.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct Components {
    pub button: ButtonStyles,
    pub checkbox: ComponentStyle,
    pub switch: ComponentStyle,
    pub radio: ComponentStyle,
    pub slider: ComponentStyle,
    pub progress: ComponentStyle,
    pub select: ComponentStyle,
    pub text_field: ComponentStyle,
}
