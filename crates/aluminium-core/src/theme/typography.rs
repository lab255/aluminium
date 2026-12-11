//! The theme's type scale: named text roles and their fonts.

use super::LazyTheme;
use crate::protocol::{FontFamily, Prop, TextStyle};
use crate::view::{ElementBuilder, Text};
use std::rc::Rc;

/// A named text role from the theme's type scale.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum TextRole {
    LargeTitle,
    Title1,
    Title2,
    Title3,
    Headline,
    Body,
    Callout,
    Footnote,
    Caption,
}

impl TextRole {
    /// Every role, largest first.
    pub const ALL: [TextRole; 9] = [
        TextRole::LargeTitle,
        TextRole::Title1,
        TextRole::Title2,
        TextRole::Title3,
        TextRole::Headline,
        TextRole::Body,
        TextRole::Callout,
        TextRole::Footnote,
        TextRole::Caption,
    ];
}

/// A font weight on the usual 100–900 scale.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct FontWeight(pub u16);

impl FontWeight {
    pub const REGULAR: FontWeight = FontWeight(400);
    pub const MEDIUM: FontWeight = FontWeight(500);
    pub const SEMIBOLD: FontWeight = FontWeight(600);
    pub const BOLD: FontWeight = FontWeight(700);

    /// Whether the protocol's `Bold` flag renders this weight. The protocol
    /// has only regular and bold, so semibold and heavier are bold.
    pub const fn is_bold(self) -> bool {
        self.0 >= 600
    }
}

/// The font of one text role.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct TypeStyle {
    pub family: FontFamily,
    /// Size in logical points.
    pub size: f32,
    pub weight: FontWeight,
    /// Line height in logical points. Carried for themed controls; the
    /// protocol has no line-height prop yet, so native labels use the
    /// platform's line height for the font.
    pub line_height: f32,
}

impl TypeStyle {
    /// A system-font style.
    pub const fn new(size: f32, weight: FontWeight, line_height: f32) -> Self {
        Self {
            family: FontFamily::System,
            size,
            weight,
            line_height,
        }
    }

    /// The same style in another family.
    pub const fn with_family(mut self, family: FontFamily) -> Self {
        self.family = family;
        self
    }

    /// The protocol text style this measures and renders with.
    pub fn text_style(&self) -> TextStyle {
        TextStyle {
            size: self.size,
            bold: self.weight.is_bold(),
            family: self.family,
        }
    }
}

/// A [`TypeStyle`] for every [`TextRole`].
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct TypeScale {
    pub large_title: TypeStyle,
    pub title1: TypeStyle,
    pub title2: TypeStyle,
    pub title3: TypeStyle,
    pub headline: TypeStyle,
    pub body: TypeStyle,
    pub callout: TypeStyle,
    pub footnote: TypeStyle,
    pub caption: TypeStyle,
    /// Scale every role by `platform body size / body.size` when resolving,
    /// so the whole scale starts from the platform's body font (reported by
    /// [`PlatformMetrics::body_font`](crate::metrics::PlatformMetrics::body_font)).
    /// [`Theme::system`](super::Theme::system) sets it; a fixed design
    /// scale such as [`Theme::aluminium`](super::Theme::aluminium) does not.
    pub relative_to_platform_body: bool,
}

impl TypeScale {
    /// The unscaled style for `role`.
    pub fn get(&self, role: TextRole) -> TypeStyle {
        match role {
            TextRole::LargeTitle => self.large_title,
            TextRole::Title1 => self.title1,
            TextRole::Title2 => self.title2,
            TextRole::Title3 => self.title3,
            TextRole::Headline => self.headline,
            TextRole::Body => self.body,
            TextRole::Callout => self.callout,
            TextRole::Footnote => self.footnote,
            TextRole::Caption => self.caption,
        }
    }

    /// Replace the style for `role`.
    pub fn set(&mut self, role: TextRole, style: TypeStyle) {
        let slot = match role {
            TextRole::LargeTitle => &mut self.large_title,
            TextRole::Title1 => &mut self.title1,
            TextRole::Title2 => &mut self.title2,
            TextRole::Title3 => &mut self.title3,
            TextRole::Headline => &mut self.headline,
            TextRole::Body => &mut self.body,
            TextRole::Callout => &mut self.callout,
            TextRole::Footnote => &mut self.footnote,
            TextRole::Caption => &mut self.caption,
        };
        *slot = style;
    }

    /// The style for `role` on a platform whose body font is
    /// `platform_body`, applying [`TypeScale::relative_to_platform_body`].
    pub fn resolve(&self, role: TextRole, platform_body: &TextStyle) -> TypeStyle {
        let mut style = self.get(role);
        if self.relative_to_platform_body && self.body.size > 0.0 {
            let ratio = platform_body.size / self.body.size;
            style.size *= ratio;
            style.line_height *= ratio;
        }
        style
    }
}

impl Text {
    /// Use a text role from the current theme's type scale: its size,
    /// weight and family. The font is reactive, so switching to a theme with
    /// a different type scale re-measures and re-lays out the label.
    ///
    /// Font settings made *before* this call (`font_size`, `bold`, a
    /// non-system `font_family`) are kept and override the role. Settings
    /// made after it are overridden by the role, so call this first.
    ///
    /// Named `text_style` rather than `style` because every builder's
    /// `style` already replaces its whole layout [`Style`](crate::Style).
    pub fn text_style(mut self, role: TextRole) -> Self {
        let el = self.el_mut();
        let keep_size = el.style.font_size.is_some();
        let keep_bold = el.style.bold;
        let keep_family = el.style.font_family != FontFamily::System;
        let theme = Rc::new(LazyTheme::default());
        if !keep_size {
            let theme = theme.clone();
            el.dyn_props.push(Rc::new(move || {
                Prop::FontSize(theme.get().type_style(role).size)
            }));
        }
        if !keep_bold {
            let theme = theme.clone();
            el.dyn_props.push(Rc::new(move || {
                Prop::Bold(theme.get().type_style(role).weight.is_bold())
            }));
        }
        if !keep_family {
            el.dyn_props.push(Rc::new(move || {
                Prop::FontFamily(theme.get().type_style(role).family)
            }));
        }
        self
    }
}
