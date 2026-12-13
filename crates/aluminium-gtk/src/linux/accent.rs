//! The desktop's accent colour in the theme's named colours.
//!
//! The portal's `accent-color` (GNOME 47+, KDE) reaches the toolkit's
//! named colours only through libadwaita 1.6+'s style manager. Elsewhere
//! (no libadwaita, libadwaita before 1.6, or an accent a test simulates)
//! the backend defines them itself in a provider above the theme:
//!
//! * `accent_bg_color` and `theme_selected_bg_color`: the accent as given
//!   (what [`SystemColor::Accent`] reads);
//! * `accent_color`: the accent as text on the window, by libadwaita's
//!   own rule (OKLab lightness at most 0.5 in light, at least 0.85 in
//!   dark), so it stays legible in both (what [`SystemColor::Link`]
//!   reads);
//! * on GTK 4.16+, the same as libadwaita 1.6's CSS variables
//!   (`--accent-bg-color`, `--accent-color`), which its widgets paint
//!   with.
//!
//! Without libadwaita and with no accent to define, only `accent_color`
//! is defined: the theme's own `accent_bg_color` by the same rule. GTK's
//! built-in Adwaita (4.16+) names one `accent_color` for both variants,
//! the fill, which is not legible text on a dark window.
//!
//! The provider holds one variant (GTK before 4.16 has no media queries);
//! it is reloaded when the appearance flips. The palette is keyed by the
//! accent too and lays the same colours over what it reads (see
//! `palette::set_accent`), so a change re-reads it and every system
//! colour is re-applied.
//!
//! [`SystemColor::Accent`]: aluminium_core::protocol::SystemColor::Accent
//! [`SystemColor::Link`]: aluminium_core::protocol::SystemColor::Link

use aluminium_core::protocol::Rgba;
use gtk4::gdk;
use std::cell::Cell;

/// The provider and what it defines.
pub(crate) struct AccentCss {
    provider: gtk4::CssProvider,
    /// The display it is registered on, to remove it from when the backend
    /// goes (another backend in the process must not inherit the accent).
    display: Option<gdk::Display>,
    /// The accent and variant last applied.
    applied: Cell<Option<(Option<Rgba>, bool)>>,
}

impl Drop for AccentCss {
    fn drop(&mut self) {
        if let Some(display) = &self.display {
            gtk4::style_context_remove_provider_for_display(display, &self.provider);
        }
    }
}

impl AccentCss {
    /// Register an empty provider on the default display, above the app's
    /// own sheet so the colours win over the theme's.
    pub(crate) fn new() -> Self {
        let provider = gtk4::CssProvider::new();
        let display = gdk::Display::default();
        if let Some(display) = &display {
            gtk4::style_context_add_provider_for_display(
                display,
                &provider,
                gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
            );
        }
        AccentCss {
            provider,
            display,
            applied: Cell::new(None),
        }
    }

    /// Define the named colours for `accent` in the `dark` or light
    /// variant (`None`: leave the theme's, but for the text variant
    /// without libadwaita).
    pub(crate) fn apply(&self, accent: Option<Rgba>, dark: bool) {
        let wanted = Some((accent, dark));
        if self.applied.replace(wanted) == wanted {
            return;
        }
        let sheet = match accent {
            Some(accent) => sheet(accent, dark),
            None if !super::adw::enabled() => {
                // The theme's own fill, read with nothing of ours over it.
                self.provider.load_from_string("");
                super::palette::lookup_color("accent_bg_color")
                    .or_else(|| super::palette::lookup_color("theme_selected_bg_color"))
                    .map(|fill| text_sheet(fill, dark))
                    .unwrap_or_default()
            }
            None => String::new(),
        };
        self.provider.load_from_string(&sheet);
    }
}

/// The style sheet that defines only the text variant of the theme's
/// `fill`.
fn text_sheet(fill: Rgba, dark: bool) -> String {
    let text = hex(standalone(fill, dark));
    let mut css = format!("@define-color accent_color {text};\n");
    if gtk4::minor_version() >= 16 {
        css.push_str(&format!(":root {{ --accent-color: {text}; }}\n"));
    }
    css
}

/// The style sheet that makes `accent` the theme's accent in one variant.
fn sheet(accent: Rgba, dark: bool) -> String {
    let bg = hex(accent);
    let text = hex(standalone(accent, dark));
    let mut css = format!(
        "@define-color accent_bg_color {bg};\n\
         @define-color theme_selected_bg_color {bg};\n\
         @define-color accent_color {text};\n"
    );
    // GTK 4.16 has CSS variables (libadwaita 1.6 paints with them);
    // earlier versions warn on them.
    if gtk4::minor_version() >= 16 {
        css.push_str(&format!(
            ":root {{ --accent-bg-color: {bg}; --accent-color: {text}; }}\n"
        ));
    }
    css
}

/// The accent as text on the window background: libadwaita's
/// `--standalone-color-oklab` (`min(l, 0.5)` in light, `max(l, 0.85)` in
/// dark), clipped to sRGB.
pub(crate) fn standalone(accent: Rgba, dark: bool) -> Rgba {
    let [l, a, b] = oklab(accent);
    let l = if dark { l.max(0.85) } else { l.min(0.5) };
    from_oklab([l, a, b], accent.a)
}

fn hex(c: Rgba) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b)
}

fn to_linear(v: u8) -> f64 {
    let v = f64::from(v) / 255.0;
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(v: f64) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// sRGB to OKLab (Björn Ottosson's matrices).
fn oklab(c: Rgba) -> [f64; 3] {
    let (r, g, b) = (to_linear(c.r), to_linear(c.g), to_linear(c.b));
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
    ]
}

fn from_oklab([l, a, b]: [f64; 3], alpha: u8) -> Rgba {
    let l_ = l + 0.396_337_777_4 * a + 0.215_803_757_3 * b;
    let m_ = l - 0.105_561_345_8 * a - 0.063_854_172_8 * b;
    let s_ = l - 0.089_484_177_5 * a - 1.291_485_548_0 * b;
    let (l3, m3, s3) = (l_.powi(3), m_.powi(3), s_.powi(3));
    let r = 4.076_741_662_1 * l3 - 3.307_711_591_3 * m3 + 0.230_969_929_2 * s3;
    let g = -1.268_438_004_6 * l3 + 2.609_757_401_1 * m3 - 0.341_319_396_5 * s3;
    let b = -0.004_196_086_3 * l3 - 0.703_418_614_7 * m3 + 1.707_614_701_0 * s3;
    Rgba::new(from_linear(r), from_linear(g), from_linear(b), alpha)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklab_round_trips() {
        for c in [
            Rgba::rgb(0x35, 0x84, 0xe4),
            Rgba::rgb(0, 0, 0),
            Rgba::rgb(255, 255, 255),
            Rgba::rgb(0xe0, 0x1b, 0x24),
        ] {
            assert_eq!(from_oklab(oklab(c), 255), c, "{c:?}");
        }
    }

    #[test]
    fn standalone_accent_follows_libadwaita() {
        // Adwaita's blue: accent_bg_color #3584e4; libadwaita 1.6 gives
        // accent_color #0461be in light and #81d0ff in dark from it (the
        // stylesheet's oklab rule); within one step for rounding.
        let blue = Rgba::rgb(0x35, 0x84, 0xe4);
        let near = |got: Rgba, want: Rgba| {
            let d = |x: u8, y: u8| (i16::from(x) - i16::from(y)).abs();
            assert!(
                d(got.r, want.r) <= 2 && d(got.g, want.g) <= 2 && d(got.b, want.b) <= 2,
                "{got:?} is not {want:?}"
            );
        };
        near(standalone(blue, false), Rgba::rgb(0x04, 0x61, 0xbe));
        near(standalone(blue, true), Rgba::rgb(0x81, 0xd0, 0xff));
    }
}
