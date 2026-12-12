//! Platform metrics: how big native controls are, which font is the body
//! font, and what system colours look like.
//!
//! Layout used to bake AppKit's control sizes into the core for every
//! platform. A backend now reports its own numbers through
//! [`PlatformMetrics`], installed with
//! [`UiCore::set_metrics`](crate::UiCore::set_metrics) before `init`.
//! Backends that report nothing get [`DefaultMetrics`], which holds the
//! original constants, so their geometry does not move.

use crate::protocol::{
    Appearance, ControlSize, FontMetrics, Rgba, Size, SystemColor, TextStyle, WidgetKind,
};
use crate::style::{Edges, DEFAULT_FONT_SIZE};
use crate::theme::{LayoutMetrics, Platform};

/// How a native control of one kind sizes itself, in logical points.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct ControlMetrics {
    /// Chrome the control adds around its measured text: bezel, border,
    /// checkbox glyph or chevron. Applies to text-measured kinds (`Label`,
    /// `Button`, `Checkbox`, `RadioGroup` per row, `Select`); zero for the
    /// rest.
    pub chrome: Size,
    /// Frame width used when the style leaves width `Auto`. `None` means the
    /// width is intrinsic (measured text plus chrome, or flex sizing).
    pub default_width: Option<f32>,
    /// Frame height used when the style leaves height `Auto`, at the body
    /// font size. `None` means intrinsic.
    pub default_height: Option<f32>,
    /// How much `default_height` grows per point of font size above the
    /// body size, rounded to whole points. Text fields use it so a larger
    /// font gets a taller bezel; a font smaller than the body never shrinks
    /// the control.
    pub height_per_font_point: f32,
    /// The smallest frame layout may give the control, on each axis: flex
    /// shrink never takes it below this. An explicit width or height is the
    /// preferred size, so the floor is the smaller of the two; an explicit
    /// minimum in the app's style (0 included) wins outright. `None` means
    /// no platform minimum (the layout engine's own content-based minimum
    /// still applies).
    pub min_size: Option<Size>,
    /// The control's text inset: the distance from the top of its frame to
    /// the top of its first line's text box. `None` when the kind has no
    /// text or the backend does not report it. The first baseline is this
    /// plus the font's ascent ([`ControlMetrics::first_baseline`]), so the
    /// inset holds at any font size, which a baseline offset would not.
    pub text_inset: Option<f32>,
    /// How far the visible edge of the control (its bezel or glyph) is
    /// inside its frame, per edge: AppKit's alignment-rect insets. Zero
    /// means the visible edge is the frame.
    pub alignment_insets: Edges,
}

impl ControlMetrics {
    /// Metrics with only a chrome inset.
    pub const fn chrome(width: f32, height: f32) -> Self {
        Self {
            chrome: Size::new(width, height),
            default_width: None,
            default_height: None,
            height_per_font_point: 0.0,
            min_size: None,
            text_inset: None,
            alignment_insets: Edges::all(0.0),
        }
    }

    /// Metrics with only a fixed default frame size.
    pub const fn fixed(width: f32, height: f32) -> Self {
        Self {
            chrome: Size::new(0.0, 0.0),
            default_width: Some(width),
            default_height: Some(height),
            height_per_font_point: 0.0,
            min_size: None,
            text_inset: None,
            alignment_insets: Edges::all(0.0),
        }
    }

    /// Replace the chrome inset.
    pub const fn with_chrome(mut self, width: f32, height: f32) -> Self {
        self.chrome = Size::new(width, height);
        self
    }

    /// Replace the default frame size.
    pub const fn with_default_size(mut self, width: Option<f32>, height: Option<f32>) -> Self {
        self.default_width = width;
        self.default_height = height;
        self
    }

    /// Replace the per-font-point height growth.
    pub const fn with_height_per_font_point(mut self, value: f32) -> Self {
        self.height_per_font_point = value;
        self
    }

    /// Replace the minimum frame size.
    pub const fn with_min_size(mut self, width: f32, height: f32) -> Self {
        self.min_size = Some(Size::new(width, height));
        self
    }

    /// Replace the text inset (see [`ControlMetrics::text_inset`]).
    pub const fn with_text_inset(mut self, text_inset: f32) -> Self {
        self.text_inset = Some(text_inset);
        self
    }

    /// The distance from the top of the frame to the first baseline, for
    /// text with `font`'s metrics: the text inset plus the ascent. `None`
    /// when the control reports no text inset.
    pub fn first_baseline(&self, font: &FontMetrics) -> Option<f32> {
        self.text_inset.map(|inset| inset + font.ascent)
    }

    /// Replace the alignment-rect insets.
    pub const fn with_alignment_insets(mut self, insets: Edges) -> Self {
        self.alignment_insets = insets;
        self
    }

    /// The minimum layout actually enforces for text at `font_size` (the
    /// platform body size being `body_size`): [`ControlMetrics::min_size`]
    /// capped on each axis at the control's default size. A backend that
    /// builds its metrics from [`DefaultMetrics`] and reports a smaller
    /// natural size (AppKit's 16pt slider) is therefore not stretched by a
    /// minimum it inherited. Polish checks should read this, not
    /// `min_size`, so they agree with layout.
    pub fn effective_min_size(&self, font_size: f32, body_size: f32) -> Option<Size> {
        let min = self.min_size?;
        let cap = |min: f32, default: Option<f32>| default.map_or(min, |d| min.min(d));
        Some(Size::new(
            cap(min.width, self.default_width),
            cap(min.height, self.default_height_for(font_size, body_size)),
        ))
    }

    /// The default height for text at `font_size`, given the platform body
    /// size `body_size`. `None` when the height is intrinsic.
    pub fn default_height_for(&self, font_size: f32, body_size: f32) -> Option<f32> {
        self.default_height
            .map(|h| h + ((font_size - body_size).max(0.0) * self.height_per_font_point).round())
    }
}

/// Sizes, fonts and colours as the platform defines them. Provided by the
/// backend; the core's layout and theme engine read it instead of
/// hard-coding one platform's numbers.
///
/// Implementations must be pure: the core may call any method any number of
/// times during layout and expects the same answer for the same arguments.
pub trait PlatformMetrics {
    /// The chrome and default frame of a native `kind` control at `size`.
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics;

    /// The platform's body font. Text whose style sets no size is measured
    /// at this size (and native backends render their default font, which
    /// must be this one).
    fn body_font(&self) -> TextStyle;

    /// A concrete value for a system colour in the given appearance, for the
    /// places where the core needs a number rather than a colour the
    /// backend resolves (blending, contrast checks, themed-tier fills).
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba;

    /// The platform whose design system applies. Defaults to the platform
    /// the binary was compiled for ([`Platform::current`]).
    fn platform(&self) -> Platform {
        Platform::current()
    }

    /// The platform's spacing conventions, for `Theme::system()`. Defaults
    /// to the starting table for [`PlatformMetrics::platform`]
    /// ([`LayoutMetrics::for_platform`]); a backend that measures its own
    /// containers overrides it.
    fn layout_metrics(&self) -> LayoutMetrics {
        LayoutMetrics::for_platform(self.platform())
    }
}

/// The metrics the core used before backends could report their own: AppKit
/// regular-size controls at a 13pt body font. The headless backend uses
/// them, and so does any backend that never calls
/// [`UiCore::set_metrics`](crate::UiCore::set_metrics).
///
/// `ControlSize` is ignored: every size gets the regular metrics. It
/// reports [`Platform::MacOS`] and the macOS starting layout metrics on
/// every host, so headless layout is the same everywhere.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct DefaultMetrics;

impl PlatformMetrics for DefaultMetrics {
    fn control_metrics(&self, kind: WidgetKind, _size: ControlSize) -> ControlMetrics {
        match kind {
            // Native label cells pad the text horizontally (AppKit's
            // NSTextFieldCell insets 2pt per side); without this, labels
            // clip their last glyph.
            // Text insets: the text box is centred in the
            // vertical chrome, so each inset is half of it.
            WidgetKind::Label => ControlMetrics::chrome(4.0, 0.0).with_text_inset(0.0),
            // AppKit's push-button fitting size is text + 24pt wide, text +
            // 8pt tall (24pt bezel at the 13pt default font); the bezel does
            // not stretch, so wider insets only add dead space around it.
            WidgetKind::Button => ControlMetrics::chrome(24.0, 8.0).with_text_inset(4.0),
            // A RadioGroup row carries the same glyph + spacing chrome as a
            // Checkbox; its height inset applies per row. The native glyph
            // rides within the text's line box, so the vertical inset is
            // zero: a row is exactly one line tall (AppKit fitting: text +
            // 22pt × 16pt).
            WidgetKind::Checkbox | WidgetKind::RadioGroup => {
                ControlMetrics::chrome(22.0, 0.0).with_text_inset(0.0)
            }
            // Text fields: 180pt wide by default (NumberInput adds 20pt for
            // the arrows). At the 13pt body font they are the natural AppKit
            // control height (24pt bezel), and each point of font size above
            // that adds 1.2pt, rounded: an approximation of how the bezel
            // grows around taller text.
            // The bezel never draws shorter than its natural 24pt.
            WidgetKind::TextInput | WidgetKind::SecureInput => ControlMetrics::fixed(180.0, 24.0)
                .with_chrome(12.0, 10.0)
                .with_height_per_font_point(1.2)
                .with_min_size(0.0, 24.0)
                .with_text_inset(5.0),
            WidgetKind::NumberInput => ControlMetrics::fixed(200.0, 24.0)
                .with_chrome(12.0, 10.0)
                .with_height_per_font_point(1.2)
                .with_min_size(0.0, 24.0)
                .with_text_inset(5.0),
            // Bezel, chevron control, and cell margins around the widest
            // item title (measured on AppKit). No fixed default: a Select is
            // text-measured, so a long option list never truncates to an
            // arbitrary width.
            WidgetKind::Select => ControlMetrics::chrome(32.0, 8.0).with_text_inset(4.0),
            // At least one knob wide (AppKit's regular knob is about 21pt),
            // and the knob's height.
            WidgetKind::Slider => ControlMetrics::fixed(180.0, 24.0).with_min_size(24.0, 24.0),
            WidgetKind::TextArea => ControlMetrics::fixed(240.0, 96.0),
            WidgetKind::Image => ControlMetrics::fixed(100.0, 100.0),
            WidgetKind::ProgressBar => ControlMetrics::fixed(180.0, 12.0).with_min_size(0.0, 12.0),
            // NSSwitch's natural 54×24 footprint; backends may centre the
            // native control inside this frame.
            // NSSwitch does not scale, so its footprint is also its minimum.
            WidgetKind::Switch => ControlMetrics::fixed(54.0, 24.0).with_min_size(54.0, 24.0),
            // A divider is drawn 1pt thick and must stay visible however
            // crowded its stack is.
            WidgetKind::Divider => ControlMetrics::default().with_min_size(1.0, 1.0),
            WidgetKind::Scroll
            | WidgetKind::Surface
            | WidgetKind::Shape
            | WidgetKind::SplitView => ControlMetrics::default(),
            // Content-sized by the app, like a text area: a reasonable
            // default footprint when it sets none (WS-1 Phase D).
            WidgetKind::WebView => ControlMetrics::fixed(320.0, 240.0),
            WidgetKind::LogView => ControlMetrics::fixed(320.0, 160.0),
        }
    }

    fn body_font(&self) -> TextStyle {
        TextStyle {
            size: DEFAULT_FONT_SIZE,
            ..TextStyle::default()
        }
    }

    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        match appearance {
            Appearance::Dark => dark_system_color(color),
            _ => color.placeholder_rgba(),
        }
    }

    fn platform(&self) -> Platform {
        Platform::MacOS
    }

    fn layout_metrics(&self) -> LayoutMetrics {
        LayoutMetrics::macos()
    }
}

/// Static dark-appearance approximations (macOS dark aqua values), the
/// counterpart of [`SystemColor::placeholder_rgba`].
const fn dark_system_color(color: SystemColor) -> Rgba {
    match color {
        SystemColor::Label => Rgba::new(255, 255, 255, 217),
        SystemColor::SecondaryLabel => Rgba::new(255, 255, 255, 140),
        SystemColor::TertiaryLabel => Rgba::new(255, 255, 255, 64),
        SystemColor::PlaceholderText => Rgba::new(255, 255, 255, 63),
        SystemColor::Link => Rgba::rgb(65, 156, 255),
        SystemColor::Accent => Rgba::rgb(10, 132, 255),
        SystemColor::WindowBackground => Rgba::rgb(50, 50, 50),
        SystemColor::ControlBackground => Rgba::rgb(30, 30, 30),
        SystemColor::Separator => Rgba::new(255, 255, 255, 26),
        SystemColor::SelectedContentBackground => Rgba::rgb(0, 88, 208),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_text_field_height_tracks_the_font_like_the_old_formula() {
        let m = DefaultMetrics.control_metrics(WidgetKind::TextInput, ControlSize::Regular);
        for size in [8.0_f32, 13.0, 14.0, 17.0, 20.5, 32.0] {
            let old = 24.0 + ((size - DEFAULT_FONT_SIZE).max(0.0) * 1.2).round();
            assert_eq!(m.default_height_for(size, DEFAULT_FONT_SIZE), Some(old));
        }
        let label = DefaultMetrics.control_metrics(WidgetKind::Label, ControlSize::Regular);
        assert_eq!(label.default_height_for(30.0, DEFAULT_FONT_SIZE), None);
    }

    #[test]
    fn default_system_colours_follow_appearance() {
        let light = DefaultMetrics.system_color(SystemColor::Label, Appearance::Light);
        let dark = DefaultMetrics.system_color(SystemColor::Label, Appearance::Dark);
        assert_eq!(light, SystemColor::Label.placeholder_rgba());
        assert_eq!(dark, Rgba::new(255, 255, 255, 217));
    }
}
