//! Fonts: one description of the font a widget renders with, shared by the
//! widgets (as Pango attributes or a CSS class) and the measurer.
//!
//! Sizes are **absolute** Pango sizes, in logical pixels, the same unit as
//! the core's geometry (finding C6). A size of 13 draws a 13-pixel font at
//! every scale and text-scaling setting, exactly as the core measured it.
//! The font is applied even when the app never set one: the core measures
//! default text at [`DEFAULT_FONT_SIZE`] with the system family, so the
//! widget must draw it that way too, not at the theme's size.

use aluminium_core::protocol::{Figures, FontFamily, FontWeight, Rgba, TextStyle};
use aluminium_core::style::DEFAULT_FONT_SIZE;
use gtk4::glib::translate::FromGlib;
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
    /// Numeric (`Prop::FontWeight`); `Prop::Bold` sets 700 or 400.
    pub weight: FontWeight,
    pub family: FontFamily,
    /// `Prop::Figures`: proportional or tabular digits.
    pub figures: Figures,
    /// A multiple of the font's natural line height (`Prop::LineHeight`).
    pub line_height: Option<f32>,
    /// Labels only; `None` keeps the theme's colour.
    pub color: Option<Rgba>,
}

impl Default for FontState {
    fn default() -> Self {
        Self {
            size: DEFAULT_FONT_SIZE,
            weight: FontWeight::REGULAR,
            family: FontFamily::System,
            figures: Figures::Proportional,
            line_height: None,
            color: None,
        }
    }
}

impl FontState {
    /// The measurement style this font corresponds to.
    pub(crate) fn text_style(&self) -> TextStyle {
        TextStyle::new(self.size)
            .weight(self.weight)
            .family(self.family)
            .figures(self.figures)
            .line_height(self.line_height)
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

    /// What a registered family draws with, if it has a usable face.
    fn resolved(&self) -> Option<super::fonts::Resolved> {
        match self.family {
            FontFamily::Named(id) => {
                super::fonts::resolve(id, self.weight, self.size, self.figures)
            }
            _ => None,
        }
    }

    /// The CSS declarations selecting this font, for widgets without a
    /// Pango attribute API. Colour is not included (it applies to labels
    /// only, which use attributes).
    pub(crate) fn css_declarations(&self) -> String {
        let resolved = self.resolved();
        let mut css = format!(
            "font-size: {}px; font-weight: {};",
            css_number(self.size),
            resolved.as_ref().map_or(self.weight.0, |r| r.weight)
        );
        if let Some(factor) = self.line_height {
            css.push_str(&format!(" line-height: {};", css_number(factor)));
        }
        let mut tabular = self.figures == Figures::Tabular;
        match self.family {
            FontFamily::Mono => css.push_str(" font-family: monospace;"),
            FontFamily::MonoDigits => tabular = true,
            FontFamily::Named(_) => {
                if let Some(resolved) = resolved {
                    css.push_str(&format!(
                        " font-family: \"{}\";",
                        css_string(&resolved.family)
                    ));
                    if let Some(settings) = resolved.css_variations() {
                        css.push_str(&format!(" font-variation-settings: {settings};"));
                    }
                }
            }
            _ => {}
        }
        if tabular {
            css.push_str(" font-feature-settings: \"tnum\" 1;");
        }
        css
    }

    /// A CSS class name unique to this font (colour excluded), so widgets
    /// sharing a font share one stylesheet rule.
    pub(crate) fn css_class(&self) -> String {
        let family = match self.family {
            FontFamily::System => "sys".to_string(),
            FontFamily::Mono => "mono".to_string(),
            FontFamily::MonoDigits => "tnum".to_string(),
            // What it resolves to now: the system font until registered,
            // then a class of its own, so a registration gets a new rule.
            FontFamily::Named(_) => match self.resolved() {
                Some(resolved) => {
                    let mut hasher = std::collections::hash_map::DefaultHasher::new();
                    std::hash::Hash::hash(&resolved, &mut hasher);
                    format!("f{:x}", std::hash::Hasher::finish(&hasher))
                }
                None => "sys".to_string(),
            },
            _ => "sys".to_string(),
        };
        let family = match self.figures {
            Figures::Tabular => format!("{family}-tf"),
            _ => family,
        };
        let weight = match self.weight {
            FontWeight::REGULAR => "r".to_string(),
            FontWeight::BOLD => "b".to_string(),
            other => format!("w{}", other.0),
        };
        let line_height = self
            .line_height
            .map(|f| format!("-lh{}", css_number(f).replace('.', "_")))
            .unwrap_or_default();
        format!(
            "alu-font-{}-{weight}-{family}{line_height}",
            css_number(self.size).replace('.', "_"),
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
    let resolved = match style.family {
        FontFamily::Named(id) => super::fonts::resolve(id, style.weight, style.size, style.figures),
        _ => None,
    };
    // Pango weights are the CSS numbers (100 to 1000).
    let weight = resolved.as_ref().map_or(style.weight.0, |r| r.weight);
    let weight = i32::from(weight.clamp(1, 1000));
    // SAFETY: `PangoWeight` is an int; any value is valid, and gtk-rs
    // maps the named ones to their variants.
    list.insert(pango::AttrInt::new_weight(unsafe {
        pango::Weight::from_glib(weight)
    }));
    if let Some(factor) = style.line_height.filter(|f| f.is_finite() && *f > 0.0) {
        list.insert(pango::AttrFloat::new_line_height(f64::from(factor)));
    }
    let mut tabular = style.figures == Figures::Tabular;
    match style.family {
        FontFamily::Mono => list.insert(pango::AttrString::new_family(MONO_FAMILY)),
        FontFamily::MonoDigits => tabular = true,
        // A registered family by the name its face was loaded under; one
        // with no usable face is the system font (no family attribute).
        FontFamily::Named(_) => {
            if let Some(resolved) = resolved {
                list.insert(pango::AttrString::new_family(&resolved.family));
                if let Some(variations) = resolved.variations {
                    let mut description = pango::FontDescription::new();
                    description.set_variations(Some(&variations));
                    list.insert(pango::AttrFontDesc::new(&description));
                }
            }
        }
        _ => {}
    }
    if tabular {
        list.insert(pango::AttrFontFeatures::new(TABULAR_FIGURES));
    }
    list
}

/// Whether this backend renders `family` (see `TextMeasurer::supports_family`).
/// Every registered-by-name family is rendered: one with no usable face
/// draws (and measures) in the system font.
pub(crate) fn supports_family(family: FontFamily) -> bool {
    matches!(
        family,
        FontFamily::System | FontFamily::Mono | FontFamily::MonoDigits | FontFamily::Named(_)
    )
}

/// `value` as the inside of a CSS string: quotes and backslashes escaped.
fn css_string(value: &str) -> String {
    value.replace('\\', "\\\\").replace('"', "\\\"")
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
            weight: FontWeight::BOLD,
            family: FontFamily::Mono,
            line_height: None,
            color: Some(Rgba::rgb(1, 2, 3)),
            figures: Default::default(),
        };
        assert_eq!(font.css_class(), "alu-font-12_5-b-mono");
        assert_eq!(
            font.css_declarations(),
            "font-size: 12.5px; font-weight: 700; font-family: monospace;"
        );
    }

    #[test]
    fn intermediate_weights_and_line_heights_have_their_own_rules() {
        let font = FontState {
            weight: FontWeight::SEMIBOLD,
            line_height: Some(1.5),
            ..FontState::default()
        };
        assert_eq!(font.css_class(), "alu-font-13-w600-sys-lh1_5");
        assert_eq!(
            font.css_declarations(),
            "font-size: 13px; font-weight: 600; line-height: 1.5;"
        );
        let attrs = style_attrs(&font.text_style());
        let weight = attrs
            .attributes()
            .into_iter()
            .find(|a| a.type_() == pango::AttrType::Weight)
            .and_then(|a| a.downcast_ref::<pango::AttrInt>().map(|i| i.value()));
        assert_eq!(weight, Some(600));
        let line = attrs
            .attributes()
            .into_iter()
            .find(|a| a.type_() == pango::AttrType::LineHeight)
            .and_then(|a| a.downcast_ref::<pango::AttrFloat>().map(|f| f.value()));
        assert_eq!(line, Some(1.5));
    }
}
