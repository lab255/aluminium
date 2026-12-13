//! WCAG 2 contrast, and the `contrast` check over the built-in themes.

use super::{violation, Violation};
use aluminium_core::metrics::PlatformMetrics;
pub use aluminium_core::theme::kit::CONTRAST_PAIRS;
use aluminium_core::theme::{ContrastIssue, Theme};
use aluminium_core::{Appearance, Rgba};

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

/// **`contrast`** over a theme: every pair of the core's contrast table
/// ([`CONTRAST_PAIRS`]: text, secondary text, text on fills, large text
/// and non-text UI, each at its WCAG minimum) that fails in `appearance`
/// at standard contrast. See [`theme_contrast_with`].
pub fn theme_contrast(
    theme: &Theme,
    metrics: &dyn PlatformMetrics,
    appearance: Appearance,
) -> Vec<Violation> {
    theme_contrast_with(theme, metrics, appearance, false)
}

/// [`theme_contrast`] with the platform's "increase contrast" setting on
/// or off. Built on [`Theme::contrast_report`] for `metrics`' platform
/// (WS-9C), so the rules are the core's and nowhere else: 4.5:1 for text,
/// 3:1 for large text and non-text UI (7:1 and 4.5:1 at high contrast),
/// system colours at the values that platform reports
/// ([`reference_system_color`](aluminium_core::theme::kit::reference_system_color)),
/// and a documented native exception only for that platform's own preset
/// with the pair's composited colours unchanged
/// ([`theme_contrast_exceptions`] lists those).
pub fn theme_contrast_with(
    theme: &Theme,
    metrics: &dyn PlatformMetrics,
    appearance: Appearance,
    increase_contrast: bool,
) -> Vec<Violation> {
    let report = theme.contrast_report(metrics.platform());
    report
        .issues
        .iter()
        .filter(|i| i.appearance == appearance && i.high_contrast == increase_contrast)
        .map(|issue| violation("contrast", format!("theme {:?}: {issue}", theme.name)))
        .collect()
}

/// The pairs below their minimum that [`theme_contrast_with`] waives in
/// `appearance` at the given contrast: a platform preset's documented
/// native exceptions (each issue names its
/// [`NativeException`](aluminium_core::theme::kit::NativeException) and
/// reason).
pub fn theme_contrast_exceptions(
    theme: &Theme,
    metrics: &dyn PlatformMetrics,
    appearance: Appearance,
    increase_contrast: bool,
) -> Vec<ContrastIssue> {
    theme
        .contrast_report(metrics.platform())
        .native_exceptions
        .into_iter()
        .filter(|i| i.appearance == appearance && i.high_contrast == increase_contrast)
        .collect()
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
