//! Text labels.

use super::{Element, ElementBuilder, ElementKind, View, ViewNode};
use crate::protocol::{FontFamily, Prop, Rgba, TextAlign};
use crate::style::{Align, Dim, Edges, Style};

// ---------------------------------------------------------------------------
// Leaf widgets

/// Static or reactive text.
pub struct Text {
    el: Element,
}

impl Text {
    pub fn new(text: impl Into<String>) -> Self {
        let mut el = Element::new(ElementKind::Label);
        el.push_static_prop(Prop::Text(text.into()));
        Self { el }
    }

    /// Text that re-renders when the signals read inside `f` change.
    pub fn dynamic(f: impl Fn() -> String + 'static) -> Self {
        let mut el = Element::new(ElementKind::Label);
        el.push_dynamic(Prop::Text, f);
        Self { el }
    }

    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.push_static_prop(Prop::FontSize(size));
        self
    }
    pub fn bold(mut self) -> Self {
        self.el.style.bold = true;
        self.el.push_static_prop(Prop::Bold(true));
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
    pub fn color(mut self, color: Rgba) -> Self {
        self.el.style.text_color = Some(color);
        self.el
            .push_static_prop(Prop::TextColor(Some(color.into())));
        self
    }
    pub fn dynamic_color(mut self, f: impl Fn() -> Rgba + 'static) -> Self {
        self.el
            .push_dynamic(Prop::TextColor, move || Some(f().into()));
        self
    }
    pub fn dynamic_font_size(mut self, f: impl Fn() -> f32 + 'static) -> Self {
        self.el.push_dynamic(Prop::FontSize, f);
        self
    }
    pub fn dynamic_bold(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.push_dynamic(Prop::Bold, f);
        self
    }
    pub fn font_family(mut self, v: FontFamily) -> Self {
        self.el.style.font_family = v;
        self.el.push_static_prop(Prop::FontFamily(v));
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
