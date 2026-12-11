//! Layout and text styling for views.
//!
//! A deliberately small, flexbox-shaped model: it maps 1:1 onto the layout
//! engine and stays honest about what native widgets can actually do (native
//! controls don't restyle arbitrarily — Aluminium styles *layout* richly and
//! *text* modestly).

use crate::metrics::PlatformMetrics;
use crate::protocol::{ControlSize, FontFamily, Rgba, TextAlign};

/// The body font size of [`DefaultMetrics`](crate::metrics::DefaultMetrics)
/// (AppKit's 13pt system font). Layout no longer assumes it: text with no
/// size uses the backend's [`PlatformMetrics::body_font`].
pub const DEFAULT_FONT_SIZE: f32 = 13.0;

/// A length: automatic, absolute logical points, or percent of the parent.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Dim {
    #[default]
    Auto,
    Px(f32),
    /// 0.0..=100.0
    Percent(f32),
}

/// Per-edge spacing in logical points.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Edges {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Edges {
    pub const fn all(v: f32) -> Self {
        Self {
            left: v,
            top: v,
            right: v,
            bottom: v,
        }
    }
    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self {
            left: horizontal,
            top: vertical,
            right: horizontal,
            bottom: vertical,
        }
    }
}

impl From<f32> for Edges {
    fn from(v: f32) -> Self {
        Edges::all(v)
    }
}

impl From<(f32, f32)> for Edges {
    /// (horizontal, vertical)
    fn from((h, v): (f32, f32)) -> Self {
        Edges::symmetric(h, v)
    }
}

/// Cross-axis alignment (maps to flexbox `align-items` / `align-self`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

/// Main-axis distribution (maps to flexbox `justify-content`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Justify {
    Start,
    Center,
    End,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// Full style for a view node. Users normally set these through builder
/// methods (`.padding(16)`, `.grow()`) rather than constructing `Style`.
#[derive(Clone, PartialEq, Debug)]
#[non_exhaustive]
pub struct Style {
    pub width: Dim,
    pub height: Dim,
    pub min_width: Dim,
    pub min_height: Dim,
    pub max_width: Dim,
    pub max_height: Dim,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Dim,
    pub padding: Edges,
    pub margin: Edges,
    /// Gap between children (containers only), logical points.
    pub gap: f32,
    pub align_items: Option<Align>,
    pub justify_content: Option<Justify>,
    pub align_self: Option<Align>,
    // Text
    /// Font size in logical points; `None` is the platform body size.
    pub font_size: Option<f32>,
    pub bold: bool,
    pub font_family: FontFamily,
    /// The concrete text colour set with `Text::color`, if any. Token,
    /// system and adaptive colours are applied as props and not mirrored
    /// here.
    pub text_color: Option<Rgba>,
    pub wrap: bool,
    pub text_align: TextAlign,
    /// The control's size class, set with `.control_size(..)` (and kept
    /// when `.style(..)` replaces the rest). Layout sizes the control from
    /// the platform's metrics for it.
    pub(crate) control_size: ControlSize,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            width: Dim::Auto,
            height: Dim::Auto,
            min_width: Dim::Auto,
            min_height: Dim::Auto,
            max_width: Dim::Auto,
            max_height: Dim::Auto,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Dim::Auto,
            padding: Edges::default(),
            margin: Edges::default(),
            gap: 0.0,
            align_items: None,
            justify_content: None,
            align_self: None,
            font_size: None,
            bold: false,
            font_family: FontFamily::System,
            text_color: None,
            wrap: false,
            text_align: TextAlign::Start,
            control_size: ControlSize::Regular,
        }
    }
}

impl Style {
    /// The font this style measures with. An unset size is the platform body
    /// size from [`PlatformMetrics::body_font`].
    pub(crate) fn text_style(&self, metrics: &dyn PlatformMetrics) -> crate::protocol::TextStyle {
        crate::protocol::TextStyle {
            size: self.font_size.unwrap_or_else(|| metrics.body_font().size),
            bold: self.bold,
            family: self.font_family,
        }
    }
}
