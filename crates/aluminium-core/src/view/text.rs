//! Text labels.

use super::{Element, ElementBuilder, ElementKind, View, ViewNode};
use crate::protocol::{Figures, FontFamily, FontWeight, Prop, TextAlign};
use crate::style::{Align, Dim, Style};
use crate::theme::{self, Color};

// ---------------------------------------------------------------------------
// Leaf widgets

/// Static or reactive text.
pub struct Text {
    el: Box<Element>,
}

impl Text {
    pub fn new(text: impl Into<String>) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Label));
        el.push_static_prop(Prop::Text(text.into()));
        Self { el }
    }

    /// Text that re-renders when the signals read inside `f` change.
    pub fn dynamic(f: impl Fn() -> String + 'static) -> Self {
        let mut el = Box::new(Element::new(ElementKind::Label));
        el.push_dynamic(Prop::Text, f);
        Self { el }
    }

    /// Font size in logical points. Like every text setter, the last call
    /// wins: it overrides an earlier `font_size`, `dynamic_font_size` or
    /// `text_style`, and is overridden by a later one.
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.push_static_prop(Prop::FontSize(size));
        self
    }
    /// Bold weight. Overrides an earlier `dynamic_bold` or `text_style`
    /// weight; a later one overrides it.
    pub fn bold(mut self) -> Self {
        self.el.style.bold = true;
        self.el.style.font_weight = None;
        self.el.clear_prop(Prop::FontWeight(FontWeight::REGULAR));
        self.el.push_static_prop(Prop::Bold(true));
        self
    }
    /// A numeric weight (`FontWeight::SEMIBOLD`, `FontWeight(450)`), shown
    /// and measured at that weight. Like `bold`, the last weight setter
    /// wins. A backend without
    /// [`Capabilities::font_weights`](crate::Capabilities::font_weights)
    /// shows (and measures) 600 and above as bold, the rest as regular.
    pub fn weight(mut self, weight: FontWeight) -> Self {
        debug_assert!(weight.is_valid(), "font weight {weight:?} is out of range");
        self.el.style.bold = weight.is_bold();
        self.el.clear_prop(Prop::Bold(false));
        self.el.clear_prop(Prop::FontWeight(FontWeight::REGULAR));
        if super::chrome::supports(|c| c.font_weights, "font_weights", "a numeric font weight") {
            self.el.style.font_weight = Some(weight);
            self.el.push_static_prop(Prop::FontWeight(weight));
        } else {
            self.el.style.font_weight = None;
            self.el.push_static_prop(Prop::Bold(weight.is_bold()));
        }
        self
    }
    /// Line height as a multiple of the font's natural line height (1.0 is
    /// the default), for every line including a single one. Ignored, with
    /// a warning in debug builds, by a backend without
    /// [`Capabilities::line_height`](crate::Capabilities::line_height).
    pub fn line_height(mut self, multiple: f32) -> Self {
        debug_assert!(
            multiple.is_finite() && multiple > 0.0,
            "line height {multiple} must be positive"
        );
        if super::chrome::supports(|c| c.line_height, "line_height", "a line height") {
            self.el.style.line_height = Some(multiple);
            self.el.push_static_prop(Prop::LineHeight(Some(multiple)));
        }
        self
    }
    /// Reserve the bold text footprint while leaving rendered weight reactive.
    pub fn reserve_bold(mut self) -> Self {
        self.el.reserve_bold = true;
        self
    }
    /// Reserve at least `lines` line boxes in the measured height.
    pub fn min_lines(mut self, lines: usize) -> Self {
        self.el.min_lines = lines;
        self
    }
    /// Text colour: an `Rgba`, a `SystemColor`, a theme `ColorToken` or an
    /// adaptive pair. Tokens and adaptive colours follow the theme and the
    /// window's appearance. The last `color` or `dynamic_color` call wins.
    pub fn color(mut self, color: impl Into<Color>) -> Self {
        let color = color.into();
        self.el.style.text_color = match color {
            Color::Rgba(rgba) => Some(rgba),
            _ => None,
        };
        theme::push_color_prop(&mut self.el, color, |c| Prop::TextColor(Some(c)));
        self
    }
    /// Text colour computed reactively; any colour `color` accepts. The last
    /// `color` or `dynamic_color` call wins.
    pub fn dynamic_color<C: Into<Color>>(mut self, f: impl Fn() -> C + 'static) -> Self {
        theme::push_dynamic_color_prop(&mut self.el, f, |c| Prop::TextColor(Some(c)));
        self
    }
    /// Font size computed reactively. The last font-size setter wins.
    pub fn dynamic_font_size(mut self, f: impl Fn() -> f32 + 'static) -> Self {
        self.el.push_dynamic(Prop::FontSize, f);
        self
    }
    /// Weight computed reactively. The last weight setter wins.
    pub fn dynamic_bold(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.style.font_weight = None;
        self.el.clear_prop(Prop::FontWeight(FontWeight::REGULAR));
        self.el.push_dynamic(Prop::Bold, f);
        self
    }
    /// Font family. Overrides an earlier `text_style` family; a later one
    /// overrides it.
    pub fn font_family(mut self, v: FontFamily) -> Self {
        self.el.style.font_family = v;
        self.el.push_static_prop(Prop::FontFamily(v));
        self
    }
    /// Proportional (the default) or tabular figures ([`Figures`]): with
    /// `Tabular`, every digit has the same advance, so a changing number
    /// keeps its width. Overrides an earlier `text_style`'s; a later one
    /// overrides it.
    pub fn figures(mut self, v: Figures) -> Self {
        self.el.push_static_prop(Prop::Figures(v));
        self
    }
    /// Allow wrapping onto multiple lines within the available width.
    pub fn wrap(mut self) -> Self {
        self.el.style.wrap = true;
        self.el.push_static_prop(Prop::Wrap(true));
        self
    }
    pub fn align_text(mut self, align: TextAlign) -> Self {
        self.el.style.text_align = align;
        self.el.push_static_prop(Prop::Align(align));
        self
    }
}
element_builder!(Text);
style_methods!(Text);
into_view!(Text);

impl From<&str> for View {
    fn from(s: &str) -> View {
        Text::new(s).into()
    }
}
impl From<String> for View {
    fn from(s: String) -> View {
        Text::new(s).into()
    }
}
