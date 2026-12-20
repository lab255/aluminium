//! The theme's non-colour, non-type token groups: metrics, motion
//! and the native/themed tier choice. Component styles are in
//! `components.rs`.

use super::color::Color;
use super::layout::Space;
use super::Theme;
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

/// Corner radii, in logical points: the six-step scale [`Radius`] names.
/// `none` is always 0 and has no field.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct Radii {
    /// Small parts: a checkbox, a tag, a tooltip.
    pub small: f32,
    /// Controls: buttons, fields, selects.
    pub medium: f32,
    /// Containers: cards, grouped sections, popovers.
    pub large: f32,
    /// Large containers: dialogs, sheets, windows.
    pub xl: f32,
    /// Fully rounded: a pill or a circle. Large enough for any control;
    /// whoever draws with it clamps it to half the shorter side.
    pub full: f32,
}

impl Radii {
    /// The radius `radius` names.
    pub fn get(&self, radius: Radius) -> f32 {
        match radius {
            Radius::None => 0.0,
            Radius::Small => self.small,
            Radius::Medium => self.medium,
            Radius::Large => self.large,
            Radius::Xl => self.xl,
            Radius::Full => self.full,
        }
    }
}

/// A step of the theme's radius scale ([`Radii`]).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum Radius {
    None,
    Small,
    Medium,
    Large,
    Xl,
    Full,
}

impl Radius {
    /// Every step, smallest first.
    pub const ALL: [Radius; 6] = [
        Radius::None,
        Radius::Small,
        Radius::Medium,
        Radius::Large,
        Radius::Xl,
        Radius::Full,
    ];
}

impl From<Radius> for Length {
    fn from(radius: Radius) -> Self {
        let token = match radius {
            Radius::None => return Length::Points(0.0),
            Radius::Small => MetricToken::RadiusSmall,
            Radius::Medium => MetricToken::RadiusMedium,
            Radius::Large => MetricToken::RadiusLarge,
            Radius::Xl => MetricToken::RadiusXl,
            Radius::Full => MetricToken::RadiusFull,
        };
        Length::Metric(token, 1.0)
    }
}

/// Stroke widths, in logical points. Their colours are
/// [`ColorToken::Separator`](super::ColorToken::Separator) (hairline),
/// [`ColorToken::Border`](super::ColorToken::Border) (regular) and
/// [`ColorToken::StrongBorder`](super::ColorToken::StrongBorder) (strong).
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct Strokes {
    /// Separators and hairline borders.
    pub hairline: f32,
    /// Control borders.
    pub regular: f32,
    /// Emphasis: a focused field's border, a selected item's indicator.
    pub strong: f32,
}

/// Sizes the themed tier draws with. Native controls are sized from
/// [`PlatformMetrics`](crate::metrics::PlatformMetrics) instead.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct ThemeMetrics {
    pub spacing: Spacing,
    pub radius: Radii,
    /// Hairline border width. Kept for existing styles; new ones use
    /// [`ThemeMetrics::stroke`].
    pub border_width: f32,
    /// The three stroke widths.
    pub stroke: Strokes,
    /// Control height for [`ControlSize::Small`].
    pub control_height_small: f32,
    /// Control height for [`ControlSize::Regular`].
    pub control_height_regular: f32,
    /// Control height for [`ControlSize::Large`].
    pub control_height_large: f32,
    pub focus_ring_width: f32,
    /// Gap between a control's edge and its focus ring (negative insets it).
    pub focus_ring_offset: f32,
    /// How the focus ring is drawn.
    pub focus_ring_style: FocusRingStyle,
    /// The corner radius of a group, card or boxed list
    /// ([`MetricToken::RadiusGroup`]). One name for one decision: a
    /// platform's group radius is not the same step of its radius scale
    /// everywhere (Fluent's settings card is its control radius, 4;
    /// System Settings' grouped box is 10; libadwaita's card is 12).
    pub radius_group: f32,
}

/// How a themed control draws its focus ring.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "wire", serde(rename_all = "snake_case"))]
pub enum FocusRingStyle {
    /// One ring in the focus colour, `focus_ring_offset` outside the
    /// control's edge (macOS, GNOME).
    #[default]
    Outline,
    /// Fluent's: the ring in the focus colour with a 1pt inner ring in the
    /// window background colour between it and the control, so it reads on
    /// any fill.
    TwoTone,
    /// One ring drawn inside the control's edge; the offset is ignored.
    Inset,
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
    RadiusXl,
    RadiusFull,
    BorderWidth,
    StrokeHairline,
    StrokeRegular,
    StrokeStrong,
    ControlHeightSmall,
    ControlHeightRegular,
    ControlHeightLarge,
    FocusRingWidth,
    FocusRingOffset,
    /// [`ThemeMetrics::radius_group`].
    RadiusGroup,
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
            M::RadiusXl => self.radius.xl,
            M::RadiusFull => self.radius.full,
            M::BorderWidth => self.border_width,
            M::StrokeHairline => self.stroke.hairline,
            M::StrokeRegular => self.stroke.regular,
            M::StrokeStrong => self.stroke.strong,
            M::ControlHeightSmall => self.control_height_small,
            M::ControlHeightRegular => self.control_height_regular,
            M::ControlHeightLarge => self.control_height_large,
            M::FocusRingWidth => self.focus_ring_width,
            M::FocusRingOffset => self.focus_ring_offset,
            M::RadiusGroup => self.radius_group,
        }
    }
}

/// A length that may refer to the theme: fixed points, a [`MetricToken`]
/// or a [`Space`] (each times a factor), read from the theme when the
/// length is resolved, so editing the theme carries through to every style
/// and layout that refers to it.
///
/// Component styles use it, and so do `.gap()`, `.padding()` and
/// `.margin()` on views, where a token length is a reactive style value:
/// it is resolved against the theme in scope and re-resolved (patching
/// frames only) when that theme changes.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub enum Length {
    Points(f32),
    Metric(MetricToken, f32),
    Space(Space, f32),
}

impl Length {
    /// The length in logical points under `theme`.
    pub fn resolve(self, theme: &Theme) -> f32 {
        match self {
            Length::Points(points) => points,
            Length::Metric(token, factor) => theme.metrics.get(token) * factor,
            Length::Space(space, factor) => theme.space(space) * factor,
        }
    }

    /// The length in points when it needs no theme.
    pub const fn as_points(self) -> Option<f32> {
        match self {
            Length::Points(points) => Some(points),
            _ => None,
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

impl From<Space> for Length {
    fn from(space: Space) -> Self {
        Length::Space(space, 1.0)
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

    /// The inside of a grouped row: [`Space::RowInsetHorizontal`] by
    /// [`Space::RowInsetVertical`].
    pub const ROW: Insets = Insets {
        left: Length::Space(Space::RowInsetHorizontal, 1.0),
        top: Length::Space(Space::RowInsetVertical, 1.0),
        right: Length::Space(Space::RowInsetHorizontal, 1.0),
        bottom: Length::Space(Space::RowInsetVertical, 1.0),
    };

    /// A page's margin: [`Space::WindowMargin`] at the leading and
    /// trailing edges, [`Space::WindowMarginBlock`] at the top and bottom.
    pub const PAGE: Insets = Insets {
        left: Length::Space(Space::WindowMargin, 1.0),
        top: Length::Space(Space::WindowMarginBlock, 1.0),
        right: Length::Space(Space::WindowMargin, 1.0),
        bottom: Length::Space(Space::WindowMarginBlock, 1.0),
    };

    /// The insets in logical points under `theme`.
    pub fn resolve(self, theme: &Theme) -> Edges {
        Edges {
            left: self.left.resolve(theme),
            top: self.top.resolve(theme),
            right: self.right.resolve(theme),
            bottom: self.bottom.resolve(theme),
        }
    }

    /// The insets in points when they need no theme.
    pub fn as_edges(self) -> Option<Edges> {
        Some(Edges {
            left: self.left.as_points()?,
            top: self.top.as_points()?,
            right: self.right.as_points()?,
            bottom: self.bottom.as_points()?,
        })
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

impl From<Space> for Insets {
    fn from(space: Space) -> Self {
        Insets::all(space)
    }
}

impl From<Length> for Insets {
    fn from(length: Length) -> Self {
        Insets::all(length)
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
#[cfg_attr(
    feature = "wire",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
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

/// How raised a surface is: the elevation scale. A themed container picks
/// a level; the theme's [`Elevations`] says how that level is drawn.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum Elevation {
    /// On the surface beneath: no shadow, no fill of its own.
    None,
    /// Slightly raised: a card, a bordered button.
    Raised,
    /// Floating over content: a popover, a menu, a toast.
    Overlay,
    /// A modal dialog or sheet.
    Dialog,
    /// Something being dragged.
    Drag,
}

impl Elevation {
    /// Every level, lowest first.
    pub const ALL: [Elevation; 5] = [
        Elevation::None,
        Elevation::Raised,
        Elevation::Overlay,
        Elevation::Dialog,
        Elevation::Drag,
    ];
}

/// How one elevation level is drawn.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct ElevationLevel {
    /// The shadow, if the level casts one.
    pub shadow: Option<Shadow>,
    /// The surface's fill, if the level has its own (usually a token).
    pub background: Option<Color>,
}

impl ElevationLevel {
    pub const fn new(shadow: Option<Shadow>, background: Option<Color>) -> Self {
        Self { shadow, background }
    }
}

/// How each [`Elevation`] is drawn: shadows for a shadowed design, fills
/// alone for a flat or tinted one.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct Elevations {
    pub raised: ElevationLevel,
    pub overlay: ElevationLevel,
    pub dialog: ElevationLevel,
    pub drag: ElevationLevel,
}

impl Elevations {
    /// How `level` is drawn. [`Elevation::None`] is always nothing.
    pub fn get(&self, level: Elevation) -> ElevationLevel {
        match level {
            Elevation::None => ElevationLevel::default(),
            Elevation::Raised => self.raised,
            Elevation::Overlay => self.overlay,
            Elevation::Dialog => self.dialog,
            Elevation::Drag => self.drag,
        }
    }
}

/// Which colours a theme resolves to: its standard palette, its
/// high-contrast one, or whichever the platform asks for.
///
/// Apps should normally leave this at [`Contrast::System`], the default,
/// which follows the user's platform setting. [`Contrast::Standard`] and
/// [`Contrast::High`] are typed overrides.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[cfg_attr(
    feature = "wire",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "snake_case")
)]
#[non_exhaustive]
pub enum Contrast {
    /// The standard palette, whatever the platform reports. An explicit
    /// `Standard` opts the app out of the platform's contrast setting: on
    /// Windows the Fluent preset then keeps its standard colours even under
    /// an OS contrast theme (its tokens that are system colours, such as
    /// `Label`, still take the contrast theme's values).
    Standard,
    /// The palette with the theme's high-contrast overrides
    /// ([`Theme::high_contrast`]).
    ///
    /// On Windows the Fluent preset's overrides are a Windows contrast
    /// theme's system colours, which are only high contrast while a
    /// contrast theme is active; there `High` applies them only while the
    /// platform reports one ([`Environment::increase_contrast`](crate::Environment)),
    /// and resolves the standard colours otherwise, so an app that asks for
    /// more contrast never gets less. Every other theme applies its
    /// overrides unconditionally.
    High,
    /// High when the platform reports that the user asked for more contrast
    /// ([`Environment::increase_contrast`](crate::Environment)), else
    /// standard. Re-resolves when that setting changes.
    #[default]
    System,
}

impl Contrast {
    /// Whether this resolves to high contrast when the platform's setting is
    /// `increase_contrast`, for a theme with high-contrast colours of its
    /// own. (The Fluent preset's `High` follows the platform setting; see
    /// [`Contrast::High`].)
    pub const fn is_high(self, increase_contrast: bool) -> bool {
        match self {
            Contrast::High => true,
            Contrast::System => increase_contrast,
            Contrast::Standard => false,
        }
    }
}
