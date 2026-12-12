//! WCAG 2 contrast, and the `contrast` check over the built-in themes.

use super::{violation, Violation};
use aluminium_core::metrics::PlatformMetrics;
use aluminium_core::theme::{ColorToken, Theme};
use aluminium_core::{Appearance, ColorValue, Rgba};

/// A WCAG 2 relative luminance, 0 (black) to 1 (white), of an sRGB colour
/// (alpha ignored).
pub fn relative_luminance(c: Rgba) -> f64 {
    let channel = |v: u8| {
        let s = f64::from(v) / 255.0;
        if s <= 0.040_45 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

/// The WCAG 2 contrast ratio of `fg` over `bg`, 1 to 21. A translucent
/// `fg` is composited over `bg` first.
pub fn contrast_ratio(fg: Rgba, bg: Rgba) -> f64 {
    let fg = over(fg, bg);
    let (a, b) = (relative_luminance(fg), relative_luminance(bg));
    let (hi, lo) = if a > b { (a, b) } else { (b, a) };
    (hi + 0.05) / (lo + 0.05)
}

/// `top` composited over `bottom` (source over, sRGB-encoded, as
/// compositors blend). The result takes `bottom`'s alpha.
pub fn over(top: Rgba, bottom: Rgba) -> Rgba {
    let a = f64::from(top.a) / 255.0;
    let mix = |t: u8, b: u8| (f64::from(t) * a + f64::from(b) * (1.0 - a)).round() as u8;
    Rgba::new(
        mix(top.r, bottom.r),
        mix(top.g, bottom.g),
        mix(top.b, bottom.b),
        bottom.a,
    )
}

/// A text colour token over a background token, with its minimum ratio.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ContrastPair {
    pub text: ColorToken,
    pub background: ColorToken,
    pub minimum: f64,
}

impl ContrastPair {
    /// The pairs every built-in theme must meet: body text (primary and
    /// secondary) on every background it is drawn on, and text on the
    /// accent (prominent buttons), all at 4.5:1. Tertiary text is for
    /// placeholders and disabled controls, which WCAG exempts.
    pub const TEXT: [ContrastPair; 6] = [
        ContrastPair::new(ColorToken::Label, ColorToken::WindowBackground),
        ContrastPair::new(ColorToken::SecondaryLabel, ColorToken::WindowBackground),
        ContrastPair::new(ColorToken::Label, ColorToken::ControlBackground),
        ContrastPair::new(ColorToken::SecondaryLabel, ColorToken::ControlBackground),
        ContrastPair::new(ColorToken::Label, ColorToken::ElevatedBackground),
        ContrastPair::new(ColorToken::OnAccent, ColorToken::Accent),
    ];

    pub const fn new(text: ColorToken, background: ColorToken) -> Self {
        Self {
            text,
            background,
            minimum: 4.5,
        }
    }
}

/// **`contrast`** over a theme: every [`ContrastPair::TEXT`] pair, resolved
/// in `appearance` (system colours through `metrics`), meets its minimum.
pub fn theme_contrast(
    theme: &Theme,
    metrics: &dyn PlatformMetrics,
    appearance: Appearance,
) -> Vec<Violation> {
    theme_contrast_with(theme, metrics, appearance, false)
}

/// [`theme_contrast`] with the platform's "increase contrast" setting on
/// or off: on, the theme's high-contrast overrides apply.
pub fn theme_contrast_with(
    theme: &Theme,
    metrics: &dyn PlatformMetrics,
    appearance: Appearance,
    increase_contrast: bool,
) -> Vec<Violation> {
    let rgba = |token: ColorToken| match theme.resolve_with(token, appearance, increase_contrast) {
        ColorValue::Rgba(c) => c,
        ColorValue::System(s) => metrics.system_color(s, appearance),
        _ => Rgba::rgb(0, 0, 0),
    };
    let mut out = Vec::new();
    for pair in ContrastPair::TEXT {
        let mut bg = rgba(pair.background);
        if bg.a < 255 {
            let mut window = rgba(ColorToken::WindowBackground);
            window.a = 255;
            bg = over(bg, window);
        }
        let fg = rgba(pair.text);
        let ratio = contrast_ratio(fg, bg);
        if ratio + 1e-9 < pair.minimum {
            out.push(violation(
                "contrast",
                format!(
                    "theme {:?} ({appearance:?}{}): {:?} {fg:?} on {:?} {bg:?} is \
                     {ratio:.2}:1, below {}:1",
                    theme.name,
                    if increase_contrast {
                        ", high contrast"
                    } else {
                        ""
                    },
                    pair.text,
                    pair.background,
                    pair.minimum
                ),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratios_match_the_wcag_reference_values() {
        let white = Rgba::rgb(255, 255, 255);
        let black = Rgba::rgb(0, 0, 0);
        assert!((contrast_ratio(black, white) - 21.0).abs() < 1e-9);
        assert!((contrast_ratio(white, white) - 1.0).abs() < 1e-9);
        // #767676 on white is the classic 4.54:1 grey.
        let grey = Rgba::rgb(0x76, 0x76, 0x76);
        assert!((contrast_ratio(grey, white) - 4.54).abs() < 0.01);
        // Symmetric.
        assert_eq!(contrast_ratio(grey, black), contrast_ratio(black, grey));
    }

    #[test]
    fn translucent_text_is_composited_first() {
        let white = Rgba::rgb(255, 255, 255);
        let half_black = Rgba::new(0, 0, 0, 128);
        let ratio = contrast_ratio(half_black, white);
        assert!(ratio > 3.0 && ratio < 5.0, "{ratio}");
    }
}
