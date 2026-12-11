//! Text labels.

use super::{Element, ElementBuilder, ElementKind, View, ViewNode};
use crate::protocol::{FontFamily, Prop, TextAlign};
use crate::style::{Align, Dim, Edges, Style};
use crate::theme::{self, Color};
use std::rc::Rc;

// ---------------------------------------------------------------------------
// Leaf widgets

/// Static or reactive text.
pub struct Text {
    el: Element,
}

impl Text {
    pub fn new(text: impl Into<String>) -> Self {
        let mut el = Element::new(ElementKind::Label);
        el.props.push(Prop::Text(text.into()));
        Self { el }
    }

    /// Text that re-renders when the signals read inside `f` change.
    pub fn dynamic(f: impl Fn() -> String + 'static) -> Self {
        let mut el = Element::new(ElementKind::Label);
        el.dyn_props.push(Rc::new(move || Prop::Text(f())));
        Self { el }
    }

    /// Font size in logical points. Like every text setter, the last call
    /// wins: it overrides an earlier `font_size`, `dynamic_font_size` or
    /// `text_style`, and is overridden by a later one.
    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        theme::push_static_prop(&mut self.el, Prop::FontSize(size));
        self
    }
    /// Bold weight. Overrides an earlier `dynamic_bold` or `text_style`
    /// weight; a later one overrides it.
    pub fn bold(mut self) -> Self {
        self.el.style.bold = true;
        theme::push_static_prop(&mut self.el, Prop::Bold(true));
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
        theme::push_dyn_prop(
            &mut self.el,
            Prop::FontSize(0.0),
            Rc::new(move || Prop::FontSize(f())),
        );
        self
    }
    /// Weight computed reactively. The last weight setter wins.
    pub fn dynamic_bold(mut self, f: impl Fn() -> bool + 'static) -> Self {
        theme::push_dyn_prop(
            &mut self.el,
            Prop::Bold(false),
            Rc::new(move || Prop::Bold(f())),
        );
        self
    }
    /// Font family. Overrides an earlier `text_style` family; a later one
    /// overrides it.
    pub fn font_family(mut self, v: FontFamily) -> Self {
        self.el.style.font_family = v;
        theme::push_static_prop(&mut self.el, Prop::FontFamily(v));
        self
    }
    /// Allow wrapping onto multiple lines within the available width.
    pub fn wrap(mut self) -> Self {
        self.el.style.wrap = true;
        self.el.props.push(Prop::Wrap(true));
        self
    }
    pub fn align_text(mut self, align: TextAlign) -> Self {
        self.el.style.text_align = align;
        self.el.props.push(Prop::Align(align));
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
