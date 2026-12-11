//! Fonts: one description of the font a widget renders with, shared by the
//! widgets (as Pango attributes or a CSS class) and the measurer.
//!
//! Sizes are **absolute** Pango sizes, in logical pixels, the same unit as
//! the core's geometry (finding C6). A size of 13 draws a 13-pixel font at
//! every scale and text-scaling setting, exactly as the core measured it.
//! The font is applied even when the app never set one: the core measures
//! default text at [`DEFAULT_FONT_SIZE`] with the system family, so the
//! widget must draw it that way too, not at the theme's size.

use aluminium_core::protocol::{FontFamily, Rgba, TextStyle};
use aluminium_core::style::DEFAULT_FONT_SIZE;
use gtk4::pango;

/// The Pango family `FontFamily::Mono` renders with: fontconfig's generic
/// monospace alias, which every desktop maps to its monospace face.
pub(crate) const MONO_FAMILY: &str = "monospace";

/// OpenType feature `FontFamily::MonoDigits` turns on: tabular (equal-width)
/// figures in the system face.
pub(crate) const TABULAR_FIGURES: &str = "tnum 1";

/// The font-affecting props of one widget.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct FontState {
    /// Logical pixels.
    pub size: f32,
    pub bold: bool,
    pub family: FontFamily,
    /// Labels only; `None` keeps the theme's colour.
    pub color: Option<Rgba>,
}

impl Default for FontState {
    fn default() -> Self {
        Self {
            size: DEFAULT_FONT_SIZE,
            bold: false,
            family: FontFamily::System,
            color: None,
        }
    }
}

impl FontState {
    /// The measurement style this font corresponds to.
    pub(crate) fn text_style(&self) -> TextStyle {
        TextStyle {
            size: self.size,
            bold: self.bold,
            family: self.family,
        }
    }

    /// Pango attributes selecting this font (and colour). Size, weight and
    /// family are always present, so the theme's own font size never leaks
    /// into text the core measured.
    pub(crate) fn attrs(&self) -> pango::AttrList {
        let list = style_attrs(&self.text_style());
        if let Some(color) = self.color {
            // Pango wants 16-bit channels; 257 = 0xffff / 0xff.
            list.insert(pango::AttrColor::new_foreground(
                u16::from(color.r) * 257,
                u16::from(color.g) * 257,
                u16::from(color.b) * 257,
            ));
            if color.a != 255 {
                list.insert(pango::AttrInt::new_foreground_alpha(
                    u16::from(color.a) * 257,
                ));
            }
        }
        list
    }

    /// The CSS declarations selecting this font, for widgets without a
    /// Pango attribute API. Colour is not included (it applies to labels
    /// only, which use attributes).
    pub(crate) fn css_declarations(&self) -> String {
        let mut css = format!(
            "font-size: {}px; font-weight: {};",
            css_number(self.size),
            if self.bold { 700 } else { 400 }
        );
        match self.family {
            FontFamily::Mono => css.push_str(" font-family: monospace;"),
            FontFamily::MonoDigits => css.push_str(" font-feature-settings: \"tnum\" 1;"),
            _ => {}
        }
        css
    }

    /// A CSS class name unique to this font (colour excluded), so widgets
    /// sharing a font share one stylesheet rule.
    pub(crate) fn css_class(&self) -> String {
        let family = match self.family {
            FontFamily::System => "sys",
            FontFamily::Mono => "mono",
            FontFamily::MonoDigits => "tnum",
            _ => "sys",
        };
        format!(
            "alu-font-{}-{}-{family}",
            css_number(self.size).replace('.', "_"),
            if self.bold { "b" } else { "r" }
        )
    }
}

/// Attributes for a measurement style: absolute size, explicit weight, and
/// the family or feature [`FontFamily`] selects. The measurer and the
/// widgets both use this, so they cannot disagree.
pub(crate) fn style_attrs(style: &TextStyle) -> pango::AttrList {
    let list = pango::AttrList::new();
    list.insert(pango::AttrSize::new_size_absolute(
        (style.size * pango::SCALE as f32).round() as i32,
    ));
    list.insert(pango::AttrInt::new_weight(if style.bold {
        pango::Weight::Bold
    } else {
        pango::Weight::Normal
    }));
    match style.family {
        FontFamily::Mono => list.insert(pango::AttrString::new_family(MONO_FAMILY)),
        FontFamily::MonoDigits => list.insert(pango::AttrFontFeatures::new(TABULAR_FIGURES)),
        _ => {}
    }
    list
}

/// Whether this backend renders `family` (see `TextMeasurer::supports_family`).
pub(crate) fn supports_family(family: FontFamily) -> bool {
    matches!(
        family,
        FontFamily::System | FontFamily::Mono | FontFamily::MonoDigits
    )
}

/// A CSS number without a trailing `.0` (`13`, `12.5`).
fn css_number(value: f32) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if rounded.fract() == 0.0 {
        format!("{}", rounded as i64)
    } else {
        format!("{rounded}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_font_is_the_core_default_size() {
        let font = FontState::default();
        assert_eq!(font.size, DEFAULT_FONT_SIZE);
        assert_eq!(font.css_class(), "alu-font-13-r-sys");
        assert_eq!(
            font.css_declarations(),
            "font-size: 13px; font-weight: 400;"
        );
    }

    #[test]
    fn css_names_are_stable_per_font() {
        let font = FontState {
            size: 12.5,
            bold: true,
            family: FontFamily::Mono,
            color: Some(Rgba::rgb(1, 2, 3)),
        };
        assert_eq!(font.css_class(), "alu-font-12_5-b-mono");
        assert_eq!(
            font.css_declarations(),
            "font-size: 12.5px; font-weight: 700; font-family: monospace;"
        );
    }
}
