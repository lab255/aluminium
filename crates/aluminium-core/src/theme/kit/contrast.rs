//! The contrast assertion: which token pairs must contrast, by how much,
//! and the concrete values system colours are checked with.

use super::color_space::{composite, contrast_ratio};
use crate::metrics::{DefaultMetrics, PlatformMetrics};
use crate::protocol::{Appearance, ColorValue, Rgba, SystemColor};
use crate::theme::{ColorToken, Platform, Theme};

/// How text or a part of the UI is used, which sets its minimum contrast.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum ContrastClass {
    /// Body text: 4.5:1 (WCAG AA), 7:1 at high contrast (AAA).
    Text,
    /// Secondary text and links: 3:1, 4.5:1 at high contrast. Every
    /// platform's own secondary label sits between 3:1 and 4.5:1 on its
    /// window background (macOS's measures 3.8:1).
    SecondaryText,
    /// Text on an accent or selection fill: 3:1. macOS's own white on
    /// system blue measures 4.0:1 in light and 3.6:1 in dark; kits aim for
    /// 4.5:1 regardless.
    TextOnFill,
    /// Non-text UI that must be seen (focus rings, strong borders, status
    /// glyphs, the accent against the window): 3:1 (WCAG 1.4.11).
    Graphic,
}

impl ContrastClass {
    /// The minimum ratio, at standard or high contrast.
    pub const fn minimum(self, high: bool) -> f64 {
        match (self, high) {
            (ContrastClass::Text, false) => 4.5,
            (ContrastClass::Text, true) => 7.0,
            (ContrastClass::SecondaryText, false) => 3.0,
            (ContrastClass::SecondaryText, true) => 4.5,
            (ContrastClass::TextOnFill | ContrastClass::Graphic, _) => 3.0,
        }
    }
}

/// The pairs every theme is checked on: (foreground, background, class).
/// Warning is not checked as a foreground: every platform's warning hue
/// (amber) is below 3:1 on light backgrounds and is used as a fill or
/// beside an icon; text on its background is checked instead.
pub const CONTRAST_PAIRS: &[(ColorToken, ColorToken, ContrastClass)] = {
    use ColorToken as T;
    use ContrastClass as C;
    &[
        (T::Label, T::WindowBackground, C::Text),
        (T::Label, T::ControlBackground, C::Text),
        (T::Label, T::ElevatedBackground, C::Text),
        (T::Label, T::GroupBackground, C::Text),
        (T::Label, T::SidebarBackground, C::Text),
        (T::Label, T::DangerBackground, C::Text),
        (T::Label, T::WarningBackground, C::Text),
        (T::Label, T::SuccessBackground, C::Text),
        (T::Label, T::InfoBackground, C::Text),
        (T::SecondaryLabel, T::WindowBackground, C::SecondaryText),
        (T::SecondaryLabel, T::ControlBackground, C::SecondaryText),
        (T::SecondaryLabel, T::GroupBackground, C::SecondaryText),
        (T::Link, T::WindowBackground, C::SecondaryText),
        (T::Link, T::ControlBackground, C::SecondaryText),
        (T::OnAccent, T::Accent, C::TextOnFill),
        (T::SelectedLabel, T::SelectedBackground, C::TextOnFill),
        (T::FocusRing, T::WindowBackground, C::Graphic),
        (T::FocusRing, T::ControlBackground, C::Graphic),
        (T::Accent, T::WindowBackground, C::Graphic),
        (T::StrongBorder, T::ControlBackground, C::Graphic),
        (T::Danger, T::ControlBackground, C::Graphic),
        (T::Success, T::ControlBackground, C::Graphic),
        (T::Info, T::ControlBackground, C::Graphic),
    ]
};

/// A token pair below its minimum contrast.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct ContrastIssue {
    pub foreground: ColorToken,
    pub background: ColorToken,
    pub appearance: Appearance,
    /// Whether the theme was resolved at high contrast.
    pub high_contrast: bool,
    pub class: ContrastClass,
    /// The measured ratio, after compositing translucent colours.
    pub ratio: f64,
    pub minimum: f64,
}

impl std::fmt::Display for ContrastIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:?} on {:?} ({:?}{}) is {:.2}:1, below {:.1}:1",
            self.foreground,
            self.background,
            self.appearance,
            if self.high_contrast {
                ", high contrast"
            } else {
                ""
            },
            self.ratio,
            self.minimum,
        )
    }
}

impl Theme {
    /// Check every pair in [`CONTRAST_PAIRS`] in light and dark, at
    /// standard and high contrast, and return the pairs below their
    /// minimum. System colours are given the values `platform` is expected
    /// to report (see [`reference_system_color`]); translucent colours are
    /// composited over what they sit on (a background over the window
    /// background, the window background over white or black).
    pub fn contrast_issues(&self, platform: Platform) -> Vec<ContrastIssue> {
        let mut issues = Vec::new();
        for high in [false, true] {
            for appearance in [Appearance::Light, Appearance::Dark] {
                let concrete = |token: ColorToken| {
                    let value =
                        crate::theme::Color::Token(token).resolve_at(self, appearance, high);
                    match value {
                        ColorValue::System(s) => {
                            reference_system_color(platform, s, appearance, high)
                        }
                        ColorValue::Rgba(c) => c,
                    }
                };
                let base = match appearance {
                    Appearance::Dark => Rgba::rgb(0, 0, 0),
                    _ => Rgba::rgb(255, 255, 255),
                };
                let window = composite(concrete(ColorToken::WindowBackground), base);
                for &(fg, bg, class) in CONTRAST_PAIRS {
                    let bg_color = if bg == ColorToken::WindowBackground {
                        window
                    } else {
                        composite(concrete(bg), window)
                    };
                    let fg_color = composite(concrete(fg), bg_color);
                    let ratio = contrast_ratio(fg_color, bg_color);
                    let minimum = class.minimum(high);
                    // A hair of tolerance for 8-bit rounding.
                    if ratio + 1e-3 < minimum {
                        issues.push(ContrastIssue {
                            foreground: fg,
                            background: bg,
                            appearance,
                            high_contrast: high,
                            class,
                            ratio,
                            minimum,
                        });
                    }
                }
            }
        }
        issues
    }
}

/// The value a system colour is checked with on `platform`. These are
/// static approximations of what each backend reports at its default
/// accent; the backend resolves the real colour at run time.
///
/// * macOS: [`DefaultMetrics`]' values (aqua and dark aqua); at high
///   contrast, labels, separators and links strengthened the way "Increase
///   contrast" does.
/// * Windows: the WinUI text and stroke colours the Win32 backend reports,
///   with the default accent (#0078D4); at high contrast, the "Aquatic"
///   contrast theme (Windows 11's default), whichever the appearance.
/// * Linux: libadwaita 1.5's colours; at high contrast, its high-contrast
///   stylesheet's.
pub fn reference_system_color(
    platform: Platform,
    color: SystemColor,
    appearance: Appearance,
    high_contrast: bool,
) -> Rgba {
    use SystemColor as S;
    let dark = appearance == Appearance::Dark;
    // A colour by appearance.
    let ad = |light: Rgba, dark_value: Rgba| if dark { dark_value } else { light };
    match platform {
        Platform::Windows if high_contrast => match color {
            S::Label => Rgba::rgb(255, 255, 255),
            S::SecondaryLabel | S::TertiaryLabel | S::PlaceholderText | S::Separator => {
                Rgba::rgb(166, 166, 166)
            }
            S::Link => Rgba::rgb(117, 233, 252),
            S::Accent | S::SelectedContentBackground => Rgba::rgb(142, 227, 240),
            _ => Rgba::rgb(32, 32, 32),
        },
        Platform::Windows => match color {
            S::Label => ad(Rgba::new(0, 0, 0, 228), Rgba::rgb(255, 255, 255)),
            S::SecondaryLabel | S::PlaceholderText => {
                ad(Rgba::new(0, 0, 0, 158), Rgba::new(255, 255, 255, 197))
            }
            S::TertiaryLabel => ad(Rgba::new(0, 0, 0, 114), Rgba::new(255, 255, 255, 135)),
            S::Link => ad(Rgba::rgb(0, 95, 184), Rgba::rgb(153, 235, 255)),
            S::Accent | S::SelectedContentBackground => Rgba::rgb(0, 120, 212),
            S::WindowBackground => ad(Rgba::rgb(243, 243, 243), Rgba::rgb(32, 32, 32)),
            S::ControlBackground => ad(Rgba::rgb(255, 255, 255), Rgba::rgb(43, 43, 43)),
            S::Separator => ad(Rgba::new(0, 0, 0, 41), Rgba::new(255, 255, 255, 41)),
        },
        Platform::Linux => match color {
            S::Label if high_contrast => ad(Rgba::rgb(0, 0, 0), Rgba::rgb(255, 255, 255)),
            S::Label => ad(Rgba::new(0, 0, 0, 204), Rgba::rgb(255, 255, 255)),
            S::SecondaryLabel if high_contrast => {
                ad(Rgba::new(0, 0, 0, 184), Rgba::new(255, 255, 255, 204))
            }
            S::SecondaryLabel => ad(Rgba::new(0, 0, 0, 112), Rgba::new(255, 255, 255, 140)),
            S::TertiaryLabel | S::PlaceholderText => {
                ad(Rgba::new(0, 0, 0, 102), Rgba::new(255, 255, 255, 128))
            }
            S::Link => ad(Rgba::rgb(28, 113, 216), Rgba::rgb(120, 174, 237)),
            S::Accent | S::SelectedContentBackground => Rgba::rgb(53, 132, 228),
            S::WindowBackground => ad(Rgba::rgb(250, 250, 250), Rgba::rgb(36, 36, 36)),
            S::ControlBackground => ad(Rgba::rgb(255, 255, 255), Rgba::rgb(30, 30, 30)),
            S::Separator if high_contrast => {
                ad(Rgba::new(0, 0, 0, 128), Rgba::new(255, 255, 255, 128))
            }
            S::Separator => ad(Rgba::new(0, 0, 0, 31), Rgba::new(255, 255, 255, 38)),
        },
        _ if high_contrast => match color {
            S::Label => ad(Rgba::rgb(0, 0, 0), Rgba::rgb(255, 255, 255)),
            S::SecondaryLabel => ad(Rgba::new(0, 0, 0, 191), Rgba::new(255, 255, 255, 204)),
            S::TertiaryLabel | S::PlaceholderText => {
                ad(Rgba::new(0, 0, 0, 140), Rgba::new(255, 255, 255, 153))
            }
            S::Separator => ad(Rgba::new(0, 0, 0, 77), Rgba::new(255, 255, 255, 77)),
            S::Link => ad(Rgba::rgb(0, 64, 221), Rgba::rgb(102, 178, 255)),
            _ => DefaultMetrics.system_color(color, appearance),
        },
        _ => DefaultMetrics.system_color(color, appearance),
    }
}
