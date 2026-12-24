//! The design kit: a dozen parameters that [`DesignKit::build`] turns into
//! a complete, consistent [`Theme`].
//!
//! ```
//! use aluminium_core::prelude::*;
//! use aluminium_core::theme::kit::{Density, DesignKit, ElevationStyle, Neutral, RadiusScale, TypeRamp};
//!
//! let theme = DesignKit::new("Tangerine")
//!     .accent(Rgba::rgb(0xE8, 0x59, 0x0C))
//!     .neutral(Neutral::tinted(40.0, 0.02))
//!     .radius(RadiusScale::rounded(10.0))
//!     .density(Density::Comfortable)
//!     .type_scale(TypeRamp::new(FontFamily::System, 14.0, 1.2))
//!     .elevation(ElevationStyle::Shadow)
//!     .build();
//! assert_eq!(theme.name, "Tangerine");
//! ```
//!
//! How a kit becomes a theme (see `docs/THEMING.md`):
//!
//! 1. **Ramps.** The neutral parameters define one continuous OKLCH ramp
//!    per appearance (background end to foreground end, the dark ramp
//!    mirroring the light one), and the accent and status seeds are moved
//!    along their own lightness in OKLCH. There are no fixed steps: each
//!    token samples the ramp where its contrast target lands, so steps are
//!    perceptually even and every text colour passes by construction.
//! 2. **Semantic tokens.** Ramp samples are mapped onto the [`Palette`]
//!    (with high-contrast overrides), and the other parameters onto
//!    [`TypeScale`], [`ThemeMetrics`], [`LayoutMetrics`], [`Elevations`]
//!    and [`Motion`]. Every text colour is chosen by contrast against the
//!    background it sits on, so `on_accent` is white or near-black as the
//!    accent requires, never assumed. Secondary, accent, link and status
//!    text is then solved again under the hover and pressed washes, so it
//!    reads in every state: 4.5:1, or 7:1 at high contrast.
//! 3. **Component styles.** The same token-written [`Components`] table
//!    every preset uses, so a kit only has to produce tokens. One
//!    difference: a kit's slider, progress and switch tracks are filled
//!    with the separator colour.
//!
//! A kit changes appearance, not behaviour: the built theme's [`Idiom`] is
//! the platform's (`DESIGN_SYSTEM.md` §2.4), and its control tier is
//! [`ControlStyle::Themed`].
//!
//! [`Palette`]: crate::theme::Palette
//! [`TypeScale`]: crate::theme::TypeScale
//! [`ThemeMetrics`]: crate::theme::ThemeMetrics
//! [`LayoutMetrics`]: crate::theme::LayoutMetrics
//! [`Elevations`]: crate::theme::Elevations
//! [`Motion`]: crate::theme::Motion
//! [`Components`]: crate::theme::Components
//! [`Idiom`]: crate::theme::Idiom
//! [`ControlStyle::Themed`]: crate::theme::ControlStyle::Themed

mod build;
mod cache;
pub(crate) mod color_space;
pub(crate) use build::readable;
mod contrast;
#[cfg(feature = "wire")]
mod serde_impls;

#[cfg(test)]
mod states_tests;

/// The built-in kits and the default one (`DesignKit::new`), which the
/// palette golden and the contrast tests all cover.
#[cfg(test)]
pub(crate) fn built_in_kits() -> [DesignKit; 6] {
    [
        DesignKit::aluminium(),
        DesignKit::fluent(),
        DesignKit::graphite(),
        DesignKit::sorbet(),
        DesignKit::paper(),
        DesignKit::new("Default"),
    ]
}
#[cfg(test)]
mod identity_tests;
#[cfg(test)]
mod tests;

pub use cache::BuildCache;
#[cfg(test)]
pub(crate) use contrast::contrast_models;
pub use contrast::{
    reference_system_color, ContrastClass, ContrastIssue, ContrastReport, NativeException,
    CONTRAST_PAIRS, NATIVE_EXCEPTIONS,
};

use super::tokens::{Contrast, Easing, FocusRingStyle};
use super::typography::FontWeight;
use super::Platform;
use super::Theme;
use crate::protocol::{FontFamily, Rgba};

/// The accent colour a kit derives its accent colours from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum Accent {
    /// The user's system accent, resolved by the backend. Accent-derived
    /// tokens become the platform's system colours.
    System,
    /// A seed colour (alpha ignored).
    Seed(Rgba),
}

impl From<Rgba> for Accent {
    fn from(seed: Rgba) -> Self {
        Accent::Seed(seed)
    }
}

/// The neutral ramp: greys, optionally tinted towards a hue.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "wire", serde(default))]
pub struct Neutral {
    /// The tint's hue in degrees (OKLCH).
    pub hue: f32,
    /// How strongly the greys are tinted, as OKLCH chroma: 0 for pure grey;
    /// 0.01–0.03 is a visible tint. Clamped to 0–0.08.
    pub chroma: f32,
    /// How far apart backgrounds and labels sit, 0–1: 0.5 is the default; 1
    /// gives darker secondary text and more separated backgrounds.
    pub contrast: f32,
}

impl Neutral {
    /// Pure greys.
    pub const fn gray() -> Self {
        Self {
            hue: 0.0,
            chroma: 0.0,
            contrast: 0.5,
        }
    }

    /// Greys tinted towards `hue` by `chroma`.
    pub const fn tinted(hue: f32, chroma: f32) -> Self {
        Self {
            hue,
            chroma,
            contrast: 0.5,
        }
    }

    /// The same ramp with another contrast (0–1).
    pub const fn with_contrast(mut self, contrast: f32) -> Self {
        self.contrast = contrast;
        self
    }
}

impl Default for Neutral {
    fn default() -> Self {
        Self::gray()
    }
}

/// Seeds for the status colours; `None` uses the kit's default hue.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "wire", serde(default))]
pub struct StatusColors {
    #[cfg_attr(feature = "wire", serde(with = "serde_impls::hex_opt"))]
    pub danger: Option<Rgba>,
    #[cfg_attr(feature = "wire", serde(with = "serde_impls::hex_opt"))]
    pub warning: Option<Rgba>,
    #[cfg_attr(feature = "wire", serde(with = "serde_impls::hex_opt"))]
    pub success: Option<Rgba>,
    #[cfg_attr(feature = "wire", serde(with = "serde_impls::hex_opt"))]
    pub info: Option<Rgba>,
}

impl StatusColors {
    /// No seeds: every status colour uses its default hue.
    pub const fn new() -> Self {
        Self {
            danger: None,
            warning: None,
            success: None,
            info: None,
        }
    }
}

/// The shape of a kit's corners.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "wire", serde(rename_all = "snake_case"))]
pub enum RadiusStyle {
    /// Square corners everywhere (circles stay circles).
    Sharp,
    /// Rounded corners from the base radius.
    #[default]
    Rounded,
    /// Fully rounded controls; containers rounded from the base radius.
    Pill,
}

/// The radius scale: a base radius (the control radius) and a style.
/// Steps: small = base × ½, medium = base, large = base × 2, xl =
/// base × 3, which is Fluent's 2/4/8/12 at base 4.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "wire", serde(default))]
pub struct RadiusScale {
    pub base: f32,
    pub style: RadiusStyle,
}

impl RadiusScale {
    /// Rounded corners with `base` as the control radius.
    pub const fn rounded(base: f32) -> Self {
        Self {
            base,
            style: RadiusStyle::Rounded,
        }
    }

    /// Square corners.
    pub const fn sharp() -> Self {
        Self {
            base: 0.0,
            style: RadiusStyle::Sharp,
        }
    }

    /// Pill-shaped controls, containers rounded from `base`.
    pub const fn pill(base: f32) -> Self {
        Self {
            base,
            style: RadiusStyle::Pill,
        }
    }
}

impl Default for RadiusScale {
    fn default() -> Self {
        Self::rounded(6.0)
    }
}

/// How tightly a kit packs things: scales spacing, control heights, row
/// heights and layout metrics.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "wire", serde(rename_all = "snake_case"))]
pub enum Density {
    /// × 0.85.
    Compact,
    /// × 1.
    #[default]
    Regular,
    /// × 1.15.
    Comfortable,
    /// Any factor, clamped to 0.5–2.
    Factor(f32),
}

impl Density {
    /// The scale factor, clamped to 0.5–2 (a non-finite factor is 1).
    pub fn factor(self) -> f32 {
        match self {
            Density::Compact => 0.85,
            Density::Regular => 1.0,
            Density::Comfortable => 1.15,
            Density::Factor(f) if f.is_finite() => f.clamp(0.5, 2.0),
            Density::Factor(_) => 1.0,
        }
    }
}

/// The type ramp: a family, a body size and a ratio between steps. Body is
/// `base`; title 3 to large title are `base × ratio¹…⁴`; callout,
/// footnote and caption are `base ÷ ratio^½, ¹, ^1.5`; sizes round to whole
/// points.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "wire", serde(default))]
pub struct TypeRamp {
    pub family: FontFamily,
    /// The body size in logical points, clamped to 8–32.
    pub base: f32,
    /// The ratio between steps, clamped to 1–2.
    pub ratio: f32,
    /// The weight of body text.
    pub regular: FontWeight,
    /// The weight of headlines and titles.
    pub emphasis: FontWeight,
    /// Scale the ramp to the platform's body font (so the user's text size
    /// carries through), rather than using `base` as is.
    pub relative_to_platform_body: bool,
}

impl TypeRamp {
    /// A ramp in `family` from `base` by `ratio`, regular body text and
    /// semibold titles, at fixed sizes.
    pub const fn new(family: FontFamily, base: f32, ratio: f32) -> Self {
        Self {
            family,
            base,
            ratio,
            regular: FontWeight::REGULAR,
            emphasis: FontWeight::SEMIBOLD,
            relative_to_platform_body: false,
        }
    }

    /// Replace the weights.
    pub const fn weights(mut self, regular: FontWeight, emphasis: FontWeight) -> Self {
        self.regular = regular;
        self.emphasis = emphasis;
        self
    }

    /// Scale to the platform's body font.
    pub const fn relative_to_platform_body(mut self, relative: bool) -> Self {
        self.relative_to_platform_body = relative;
        self
    }
}

impl Default for TypeRamp {
    fn default() -> Self {
        Self::new(FontFamily::System, 13.0, 1.2)
    }
}

/// How a kit shows elevation.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "wire", serde(rename_all = "snake_case"))]
pub enum ElevationStyle {
    /// No shadows; raised surfaces use the elevated background (pair them
    /// with a border).
    Flat,
    /// Shadows that grow with the level.
    #[default]
    Shadow,
    /// No shadows; each level is a lighter (dark appearance) or whiter
    /// (light appearance) neutral tint.
    Tinted,
}

/// Stroke widths and how strong separators are.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "wire", serde(default, rename = "KitStroke"))]
pub struct Stroke {
    /// The hairline and regular width in logical points (strong is twice
    /// it), clamped to 0.5–4.
    pub width: f32,
    /// How visible separators and borders are, 0–1 (0.5 is the default).
    pub contrast: f32,
}

impl Stroke {
    pub const fn new(width: f32, contrast: f32) -> Self {
        Self { width, contrast }
    }
}

impl Default for Stroke {
    fn default() -> Self {
        Self::new(1.0, 0.5)
    }
}

/// Animation speed and easing.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "wire", serde(default))]
pub struct MotionStyle {
    /// A multiplier on speed: 2 halves every duration. Clamped to 0.25–4.
    pub speed: f32,
    pub easing: Easing,
}

impl MotionStyle {
    pub const fn new(speed: f32, easing: Easing) -> Self {
        Self { speed, easing }
    }
}

impl Default for MotionStyle {
    fn default() -> Self {
        Self::new(1.0, Easing::CubicBezier(0.2, 0.0, 0.0, 1.0))
    }
}

/// The focus ring every themed control draws.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "wire", serde(default))]
pub struct FocusRing {
    /// Width in logical points, clamped to 1–6.
    pub width: f32,
    /// Gap between the control and the ring, clamped to −4–6.
    pub offset: f32,
    /// The ring's colour; `None` derives it from the accent. Either way it
    /// is adjusted until it contrasts 3:1 with the backgrounds.
    #[cfg_attr(feature = "wire", serde(with = "serde_impls::hex_opt"))]
    pub color: Option<Rgba>,
    /// How it is drawn: one outline, Fluent's two-tone ring, or inset.
    pub style: FocusRingStyle,
}

impl FocusRing {
    pub const fn new(width: f32, offset: f32) -> Self {
        Self {
            width,
            offset,
            color: None,
            style: FocusRingStyle::Outline,
        }
    }

    /// The same ring drawn in `style`.
    pub const fn with_style(mut self, style: FocusRingStyle) -> Self {
        self.style = style;
        self
    }
}

impl Default for FocusRing {
    fn default() -> Self {
        Self::new(2.0, 2.0)
    }
}

/// The parameters of a design system. Plain data: build one with
/// [`DesignKit::new`] and the builder methods, load one from TOML
/// (`DesignKit::from_toml`, with the `wire` feature), or start from a
/// built-in kit ([`DesignKit::aluminium`], [`DesignKit::fluent`],
/// [`DesignKit::graphite`], [`DesignKit::sorbet`], [`DesignKit::paper`]); then
/// [`DesignKit::build`] it into a [`Theme`].
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
#[cfg_attr(feature = "wire", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "wire", serde(default))]
pub struct DesignKit {
    /// The theme's display name.
    pub name: String,
    pub accent: Accent,
    pub neutral: Neutral,
    pub status: StatusColors,
    pub radius: RadiusScale,
    pub density: Density,
    pub type_scale: TypeRamp,
    /// The regular control height at [`Density::Regular`], in logical
    /// points (small is × 0.8, large × 1.2, then each scaled by density).
    /// Clamped to 16–64.
    pub control_height: f32,
    /// Raise the regular control height (after density) to the minimum
    /// hit target of the platform the kit is built for, so controls are
    /// never smaller than the platform allows. Off by default: the height
    /// is then exactly `control_height`.
    pub fit_hit_target: bool,
    pub elevation: ElevationStyle,
    pub stroke: Stroke,
    pub motion: MotionStyle,
    pub focus_ring: FocusRing,
    /// The built theme's contrast mode. [`Contrast::System`] (the default)
    /// follows the platform; `High` builds a theme that is always at high
    /// contrast.
    pub contrast: Contrast,
}

impl DesignKit {
    /// A kit named `name` with every parameter at its default: a blue
    /// accent, grey neutrals, 6pt rounded corners, regular density, a 13pt
    /// system type ramp at ratio 1.2, shadows.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            accent: Accent::Seed(Rgba::rgb(0, 112, 230)),
            neutral: Neutral::gray(),
            status: StatusColors::new(),
            radius: RadiusScale::rounded(6.0),
            density: Density::Regular,
            type_scale: TypeRamp::new(FontFamily::System, 13.0, 1.2),
            control_height: 28.0,
            fit_hit_target: false,
            elevation: ElevationStyle::Shadow,
            stroke: Stroke::default(),
            motion: MotionStyle::default(),
            focus_ring: FocusRing::default(),
            contrast: Contrast::System,
        }
    }

    /// Aluminium's house style (`WAVE4B.md` §2.6): a quiet cobalt accent
    /// on a cool steel-grey neutral, 8pt rounded corners (12pt groups),
    /// 30pt controls, a 14pt ramp at ratio 1.2 with semibold titles, a
    /// strict 4pt grid, and a window painted with the kit's own colour.
    /// [`Theme::aluminium`] is this kit built.
    pub fn aluminium() -> Self {
        Self {
            accent: Accent::Seed(Rgba::rgb(58, 90, 216)),
            // WAVE4B §2.6: steel blue-grey (hue 250), slightly more tint and
            // contrast than wave 3's tinted(275, 0.008) at 0.5.
            neutral: Neutral::tinted(250.0, 0.012).with_contrast(0.55),
            radius: RadiusScale::rounded(8.0),
            type_scale: TypeRamp::new(FontFamily::System, 14.0, 1.2),
            // 30pt on macOS; Windows' 32 and GNOME's 34 where those are
            // the platform's minimum hit target.
            control_height: 30.0,
            fit_hit_target: true,
            ..Self::new("Aluminium")
        }
    }

    /// The Fluent 2 (WinUI 3) look as a kit: Windows blue (#0078D4) on
    /// neutral greys, Fluent's 2/4/8/12 radius scale, 32pt controls, a
    /// 14pt ramp with semibold titles, Fluent's decelerate curve and its
    /// 83 ms step. It backs `ControlStyle::Auto` on Windows and gives any
    /// platform a Fluent-styled themed tier. [`Theme::fluent`] is the
    /// exact platform preset; this kit derives its colours from ramps, so
    /// they approximate WinUI's.
    pub fn fluent() -> Self {
        Self {
            accent: Accent::Seed(Rgba::rgb(0, 120, 212)),
            neutral: Neutral::gray(),
            radius: RadiusScale::rounded(4.0),
            type_scale: TypeRamp::new(FontFamily::System, 14.0, 1.25),
            control_height: 32.0,
            // 167 ms medium (200 / 1.2); short is then 83 ms.
            motion: MotionStyle::new(1.2, Easing::CubicBezier(0.0, 0.0, 0.0, 1.0)),
            focus_ring: FocusRing::new(2.0, 1.0).with_style(FocusRingStyle::TwoTone),
            ..Self::new("Fluent")
        }
    }

    /// A dense professional tool (`WAVE4B.md` §2.6): a teal accent on
    /// near-neutral greys with strong contrast, 3pt corners, compact
    /// density, a 12pt ramp at ratio 1.15, 26pt controls, flat surfaces,
    /// strong strokes and a focus ring that touches the control.
    pub fn graphite() -> Self {
        Self {
            accent: Accent::Seed(Rgba::rgb(0x1F, 0x9E, 0x8F)),
            neutral: Neutral::tinted(250.0, 0.004).with_contrast(0.8),
            radius: RadiusScale::rounded(3.0),
            density: Density::Compact,
            type_scale: TypeRamp::new(FontFamily::System, 12.0, 1.15)
                .weights(FontWeight::REGULAR, FontWeight::SEMIBOLD),
            control_height: 26.0,
            elevation: ElevationStyle::Flat,
            stroke: Stroke::new(1.0, 0.8),
            focus_ring: FocusRing::new(2.0, 0.0),
            ..Self::new("Graphite")
        }
    }

    /// A friendly consumer app (`WAVE4B.md` §2.6): a tangerine accent on
    /// warm, soft greys, pill-shaped controls, comfortable density, a 15pt
    /// ramp at ratio 1.25 with bold titles, 34pt controls, shadows, light
    /// strokes and a wide, offset focus ring.
    pub fn sorbet() -> Self {
        Self {
            accent: Accent::Seed(Rgba::rgb(0xE8, 0x59, 0x0C)),
            neutral: Neutral::tinted(55.0, 0.015).with_contrast(0.4),
            radius: RadiusScale::pill(12.0),
            density: Density::Comfortable,
            type_scale: TypeRamp::new(FontFamily::System, 15.0, 1.25)
                .weights(FontWeight::REGULAR, FontWeight::BOLD),
            control_height: 34.0,
            elevation: ElevationStyle::Shadow,
            stroke: Stroke::new(1.0, 0.3),
            focus_ring: FocusRing::new(3.0, 2.0),
            ..Self::new("Sorbet")
        }
    }

    /// A reading and writing app (`WAVE4B.md` §2.6): an ink-red accent on
    /// warm paper greys at full contrast, square corners, regular density,
    /// a 14pt ramp at ratio 1.333 with bold titles, 30pt controls, tinted
    /// surfaces and full-strength strokes.
    pub fn paper() -> Self {
        Self {
            accent: Accent::Seed(Rgba::rgb(0xB3, 0x26, 0x1E)),
            neutral: Neutral::tinted(85.0, 0.012).with_contrast(1.0),
            radius: RadiusScale::sharp(),
            density: Density::Regular,
            type_scale: TypeRamp::new(FontFamily::System, 14.0, 1.333)
                .weights(FontWeight::REGULAR, FontWeight::BOLD),
            control_height: 30.0,
            elevation: ElevationStyle::Tinted,
            stroke: Stroke::new(1.0, 1.0),
            focus_ring: FocusRing::new(2.0, 2.0),
            ..Self::new("Paper")
        }
    }

    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = name.into();
        self
    }

    /// The accent: an [`Rgba`] seed or [`Accent::System`].
    pub fn accent(mut self, accent: impl Into<Accent>) -> Self {
        self.accent = accent.into();
        self
    }

    pub fn neutral(mut self, neutral: Neutral) -> Self {
        self.neutral = neutral;
        self
    }

    pub fn status(mut self, status: StatusColors) -> Self {
        self.status = status;
        self
    }

    pub fn radius(mut self, radius: RadiusScale) -> Self {
        self.radius = radius;
        self
    }

    pub fn density(mut self, density: Density) -> Self {
        self.density = density;
        self
    }

    pub fn type_scale(mut self, ramp: TypeRamp) -> Self {
        self.type_scale = ramp;
        self
    }

    pub fn control_height(mut self, height: f32) -> Self {
        self.control_height = height;
        self
    }

    pub fn elevation(mut self, elevation: ElevationStyle) -> Self {
        self.elevation = elevation;
        self
    }

    pub fn stroke(mut self, stroke: Stroke) -> Self {
        self.stroke = stroke;
        self
    }

    pub fn motion(mut self, motion: MotionStyle) -> Self {
        self.motion = motion;
        self
    }

    pub fn focus_ring(mut self, focus_ring: FocusRing) -> Self {
        self.focus_ring = focus_ring;
        self
    }

    pub fn contrast(mut self, contrast: Contrast) -> Self {
        self.contrast = contrast;
        self
    }

    pub fn fit_hit_target(mut self, fit: bool) -> Self {
        self.fit_hit_target = fit;
        self
    }

    /// Derive the complete theme for the platform the app runs on (see
    /// [`DesignKit::build_for`]). Never panics: out-of-range or non-finite
    /// parameters are clamped or replaced by their defaults (and reported by
    /// [`DesignKit::validate`]).
    pub fn build(&self) -> Theme {
        self.build_for(super::presets::current_platform())
    }

    /// Derive the complete theme for `platform`, whose conventions it keeps:
    /// its idiom, its minimum hit target and, with
    /// [`DesignKit::fit_hit_target`], controls at least that tall.
    ///
    /// Builds are kept ([`BuildCache`]): building a kit equal to one built
    /// before for the same platform returns a copy of that build. A
    /// built-in kit is built once per platform for the life of the
    /// process; other kits share a short most-recently-used list, so the
    /// same kit built for a preview, [`DesignKit::validate`] and
    /// [`Theme::contrast_report`] is built once.
    pub fn build_for(&self, platform: Platform) -> Theme {
        Theme::clone(&cache::build(self, platform))
    }

    /// How builds are kept from now on, process-wide; the default is
    /// [`BuildCache::Recent`] of [`BuildCache::DEFAULT_RECENT`]. A build
    /// always equals a fresh one, so this changes memory and time only:
    /// [`BuildCache::Off`] frees every kept build and builds every time.
    pub fn set_build_cache(policy: BuildCache) {
        cache::set_policy(policy);
    }

    /// The current [`BuildCache`] policy.
    pub fn build_cache() -> BuildCache {
        cache::policy()
    }

    /// Check the kit for the platform the app runs on: parameters out of
    /// range (font weights included), controls shorter than the platform's
    /// minimum hit target, and every token pair in [`CONTRAST_PAIRS`] of the
    /// built theme, in light and dark, at standard and high contrast (a kit
    /// never claims a platform's [`NativeException`]s). Returns warnings
    /// rather than failing; an empty list means the kit passes.
    ///
    /// A kit with [`Accent::System`] is checked against the platform's
    /// reference accent, with white text on it: the protocol has no system
    /// colour for text on the accent yet, so on a platform whose accent is
    /// light (Windows' high-contrast themes) the pair is reported.
    pub fn validate(&self) -> Vec<KitWarning> {
        self.validate_for(super::presets::current_platform())
    }

    /// [`DesignKit::validate`] for `platform`: its system colours (for
    /// [`Accent::System`]) and its minimum hit target.
    pub fn validate_for(&self, platform: Platform) -> Vec<KitWarning> {
        let mut warnings = build::parameter_warnings(self);
        let theme = self.build_for(platform);
        warnings.extend(build::hit_target_warning(&theme, platform));
        warnings.extend(
            theme
                .contrast_issues(platform)
                .into_iter()
                .map(KitWarning::Contrast),
        );
        warnings
    }
}

impl Default for DesignKit {
    fn default() -> Self {
        Self::new("Custom")
    }
}

/// Something [`DesignKit::validate`] found.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub enum KitWarning {
    /// A parameter was out of range or not a number; `build` used `used`.
    Parameter {
        /// The parameter's path, as in TOML (`radius.base`).
        name: &'static str,
        value: f32,
        used: f32,
    },
    /// The built theme's regular control is shorter than the platform's
    /// minimum hit target.
    HitTarget {
        platform: Platform,
        control_height: f32,
        minimum: f32,
    },
    /// A token pair of the built theme is below its minimum contrast.
    Contrast(ContrastIssue),
}

impl std::fmt::Display for KitWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KitWarning::Parameter { name, value, used } => {
                write!(f, "{name} = {value} is out of range; {used} was used")
            }
            KitWarning::HitTarget {
                platform,
                control_height,
                minimum,
            } => write!(
                f,
                "controls are {control_height}pt tall, below {platform:?}'s {minimum}pt minimum hit target"
            ),
            KitWarning::Contrast(issue) => issue.fmt(f),
        }
    }
}

/// Why a kit could not be loaded.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum KitError {
    /// The TOML did not parse, or did not describe a kit.
    #[cfg(feature = "wire")]
    #[error("design kit TOML: {0}")]
    Toml(#[from] toml::de::Error),
    /// The kit could not be written as TOML.
    #[cfg(feature = "wire")]
    #[error("design kit TOML: {0}")]
    TomlWrite(#[from] toml::ser::Error),
    /// A colour was not `#RRGGBB`, `#RRGGBBAA` or `"system"`.
    #[error("design kit colour {0:?}: expected \"#RRGGBB\", \"#RRGGBBAA\" or \"system\"")]
    Color(String),
}

#[cfg(feature = "wire")]
impl DesignKit {
    /// Load a kit from TOML. Every field is optional and defaults to
    /// [`DesignKit::new`]'s value; colours are `"#RRGGBB"` strings, and
    /// `accent` may also be `"system"`.
    ///
    /// ```toml
    /// name = "Tangerine"
    /// accent = "#E8590C"
    /// density = "comfortable"
    /// elevation = "shadow"
    ///
    /// [neutral]
    /// hue = 40.0
    /// chroma = 0.02
    ///
    /// [radius]
    /// base = 10.0
    /// style = "rounded"
    ///
    /// [type_scale]
    /// base = 14.0
    /// ratio = 1.2
    /// ```
    pub fn from_toml(source: &str) -> Result<Self, KitError> {
        Ok(toml::from_str(source)?)
    }

    /// The kit as TOML, readable by [`DesignKit::from_toml`].
    pub fn to_toml(&self) -> Result<String, KitError> {
        Ok(toml::to_string(self)?)
    }
}
