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

    pub fn font_size(mut self, size: f32) -> Self {
        self.el.style.font_size = Some(size);
        self.el.props.push(Prop::FontSize(size));
        self
    }
    pub fn bold(mut self) -> Self {
        self.el.style.bold = true;
        self.el.props.push(Prop::Bold(true));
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
    /// window's appearance.
    pub fn color(mut self, color: impl Into<Color>) -> Self {
        let color = color.into();
        if let Color::Rgba(rgba) = color {
            self.el.style.text_color = Some(rgba);
        }
        theme::push_color_prop(&mut self.el, color, |c| Prop::TextColor(Some(c)));
        self
    }
    /// Text colour computed reactively; any colour `color` accepts.
    pub fn dynamic_color<C: Into<Color>>(mut self, f: impl Fn() -> C + 'static) -> Self {
        self.el
            .dyn_props
            .push(theme::dynamic_color_prop(f, |c| Prop::TextColor(Some(c))));
        self
    }
    pub fn dynamic_font_size(mut self, f: impl Fn() -> f32 + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::FontSize(f())));
        self
    }
    pub fn dynamic_bold(mut self, f: impl Fn() -> bool + 'static) -> Self {
        self.el.dyn_props.push(Rc::new(move || Prop::Bold(f())));
        self
    }
    pub fn font_family(mut self, v: FontFamily) -> Self {
        self.el.style.font_family = v;
        self.el.props.push(Prop::FontFamily(v));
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
