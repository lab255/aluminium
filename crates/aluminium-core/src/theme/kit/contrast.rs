//! The contrast assertion: which token pairs must contrast, by how much,
//! and the concrete values system colours are checked with.

use super::color_space::{composite, contrast_ratio};
use crate::metrics::{DefaultMetrics, PlatformMetrics};
use crate::protocol::{Appearance, ColorValue, Rgba, SystemColor};
use crate::theme::{ColorToken, Platform, TerminalPair, Theme};

/// How text or a part of the UI is used, which sets its minimum contrast
/// (`DESIGN_SYSTEM.md` §9.1: 4.5:1 for text, 3:1 only for large text and
/// non-text UI).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum ContrastClass {
    /// Body text: 4.5:1 (WCAG AA), 7:1 at high contrast (AAA).
    Text,
    /// Secondary text and links, at body size: 4.5:1 at every contrast.
    SecondaryText,
    /// Text on an accent or selection fill, at body size: 4.5:1 at every
    /// contrast.
    TextOnFill,
    /// Large text (18pt, or 14pt bold, and up): 3:1, 4.5:1 at high
    /// contrast.
    LargeText,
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
            (ContrastClass::SecondaryText | ContrastClass::TextOnFill, _) => 4.5,
            (ContrastClass::LargeText, false) => 3.0,
            (ContrastClass::LargeText, true) => 4.5,
            (ContrastClass::Graphic, _) => 3.0,
        }
    }
}

/// A pair a platform preset deliberately leaves below its minimum, because
/// it mirrors the platform's own colours: an app that looks native has the
/// native contrast, and is no worse than the controls around it.
///
/// An exception applies only to that platform's preset
/// ([`Theme::native_palette`]) and only while both colours of the pair are
/// still the preset's own, at the contrast being checked. It never applies
/// to a [`DesignKit`](super::DesignKit), even one with
/// [`Accent::System`](super::Accent::System), nor to a preset whose pair
/// was edited. [`Theme::contrast_report`] lists every pair it waives
/// separately from the failures.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct NativeException {
    pub platform: Platform,
    pub foreground: ColorToken,
    pub background: ColorToken,
    /// Why the platform's value is kept, with its measured ratio.
    pub reason: &'static str,
}

const fn exception(
    platform: Platform,
    foreground: ColorToken,
    background: ColorToken,
    reason: &'static str,
) -> NativeException {
    NativeException {
        platform,
        foreground,
        background,
        reason,
    }
}

/// Every documented native exception.
pub const NATIVE_EXCEPTIONS: &[NativeException] = NATIVE_EXCEPTION_TABLE;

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
        // R5-W19: placeholder text in an empty field, at 4.5:1 on the
        // field in every appearance and contrast.
        (T::Placeholder, T::ControlBackground, C::SecondaryText),
        (T::Link, T::WindowBackground, C::SecondaryText),
        (T::Link, T::ControlBackground, C::SecondaryText),
        (T::OnAccent, T::Accent, C::TextOnFill),
        // Also the selection pill under high contrast, a graphic (3:1) that
        // takes the text colour on the selection there (R5-W10): held to
        // the text's 4.5:1, it needs no row of its own.
        (T::SelectedLabel, T::SelectedBackground, C::TextOnFill),
        (T::FocusRing, T::WindowBackground, C::Graphic),
        (T::FocusRing, T::ControlBackground, C::Graphic),
        (T::Accent, T::WindowBackground, C::Graphic),
        (T::StrongBorder, T::ControlBackground, C::Graphic),
        (T::Danger, T::ControlBackground, C::Graphic),
        (T::Success, T::ControlBackground, C::Graphic),
        (T::Info, T::ControlBackground, C::Graphic),
        // WS-9 Phase D: the accent as text, on everything it sits on.
        (T::AccentText, T::WindowBackground, C::SecondaryText),
        (T::AccentText, T::ControlBackground, C::SecondaryText),
        (T::AccentText, T::GroupBackground, C::SecondaryText),
    ]
};

/// A token pair below its minimum contrast.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct ContrastIssue {
    /// The documented exception that waives it, in
    /// [`ContrastReport::native_exceptions`]; `None` in
    /// [`ContrastReport::issues`].
    pub native_exception: Option<&'static NativeException>,
    pub foreground: ColorToken,
    pub background: ColorToken,
    pub appearance: Appearance,
    /// Whether the theme was resolved at high contrast.
    pub high_contrast: bool,
    /// At high contrast, whether system colours had the platform's
    /// contrast-theme values (`true`) or its ordinary ones (`false`: the
    /// app or the environment asked for more contrast while the system
    /// shows no contrast theme, which on Windows only an app can do).
    pub system_contrast: bool,
    pub class: ContrastClass,
    /// The measured ratio, after compositing translucent colours.
    pub ratio: f64,
    pub minimum: f64,
    /// A cell grid's pair (`WAVE6.md` §6.6), or `None` for a pair of
    /// [`CONTRAST_PAIRS`]. An ANSI colour has no token: its issue gives the
    /// grid's background token as both `foreground` and `background`. The
    /// other pairs give their tokens, or the standard style's where the
    /// theme's colour is not a token.
    pub terminal: Option<TerminalPair>,
}

impl std::fmt::Display for ContrastIssue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.terminal {
            Some(pair) => write!(f, "{pair}")?,
            None => write!(f, "{:?} on {:?}", self.foreground, self.background)?,
        }
        write!(
            f,
            " ({:?}{}) is {:.2}:1, below {:.1}:1",
            self.appearance,
            match (self.high_contrast, self.system_contrast) {
                (true, true) => ", high contrast",
                (true, false) => ", high contrast without a system contrast theme",
                _ => "",
            },
            self.ratio,
            self.minimum,
        )
    }
}

/// What [`Theme::contrast_report`] found.
#[derive(Clone, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct ContrastReport {
    /// Pairs below their minimum: failures.
    pub issues: Vec<ContrastIssue>,
    /// Pairs below their minimum that a documented [`NativeException`]
    /// waives (each issue names its exception).
    pub native_exceptions: Vec<ContrastIssue>,
}

impl Theme {
    /// Check every pair in [`CONTRAST_PAIRS`] in light and dark, at
    /// standard and high contrast, and return the failures: pairs below
    /// their minimum that no [`NativeException`] waives. See
    /// [`Theme::contrast_report`].
    pub fn contrast_issues(&self, platform: Platform) -> Vec<ContrastIssue> {
        self.contrast_report(platform).issues
    }

    /// Check every pair in [`CONTRAST_PAIRS`] in light and dark, at
    /// standard and high contrast. Pairs below their minimum are failures
    /// unless this is `platform`'s own preset ([`Theme::native_palette`])
    /// and a [`NativeException`] covers the pair with its colours still the
    /// preset's; those are reported separately.
    ///
    /// The cell grid's colours ([`Components::terminal`](crate::theme::Components::terminal))
    /// are checked too, in each appearance and model: its default text, 15
    /// of its 16 ANSI colours (all but black on a dark background and
    /// bright white on a light one), and its cursor's and selections' text
    /// (`WAVE6.md` §6.6). Their issues name the pair in
    /// [`ContrastIssue::terminal`]; no native exception applies to them.
    ///
    /// System colours are given the values `platform` is expected to report
    /// (see [`reference_system_color`]); translucent colours are composited
    /// over what they sit on (a background over the window background, the
    /// window background over white or black).
    ///
    /// On Windows high contrast is checked twice: with a contrast theme's
    /// system colours, and with the ordinary ones, since an app (or a test
    /// driver) can ask for more contrast while Windows shows no contrast
    /// theme, and the theme's high-contrast colours then meet the user's
    /// accent and the WinUI fills (R5-W10).
    pub fn contrast_report(&self, platform: Platform) -> ContrastReport {
        let mut report = ContrastReport::default();
        let native = (self.native_palette == Some(platform)).then(|| Theme::for_platform(platform));
        for (high, system) in contrast_models(platform) {
            for appearance in [Appearance::Light, Appearance::Dark] {
                for &(fg, bg, class) in CONTRAST_PAIRS {
                    let (fg_color, bg_color) =
                        measured(self, platform, appearance, (high, system), fg, bg);
                    let ratio = contrast_ratio(fg_color, bg_color);
                    let minimum = class.minimum(high);
                    // A hair of tolerance for 8-bit rounding.
                    if ratio + 1e-3 >= minimum {
                        continue;
                    }
                    // Waived only for the preset's own pair: the same tokens
                    // and the same colours as composited over the actual
                    // backdrop, so an edited background (or window behind a
                    // translucent one) is never excused.
                    let native_pair = native.as_ref().is_some_and(|preset| {
                        let same_token = |token: ColorToken| {
                            crate::theme::Color::Token(token).terminal(self, high)
                                == crate::theme::Color::Token(token).terminal(preset, high)
                        };
                        same_token(fg)
                            && same_token(bg)
                            && measured(preset, platform, appearance, (high, system), fg, bg)
                                == (fg_color, bg_color)
                    });
                    let native_exception = NATIVE_EXCEPTIONS.iter().find(|e| {
                        native_pair
                            && e.platform == platform
                            && e.foreground == fg
                            && e.background == bg
                    });
                    let issue = ContrastIssue {
                        native_exception,
                        foreground: fg,
                        background: bg,
                        appearance,
                        high_contrast: high,
                        system_contrast: system,
                        class,
                        ratio,
                        minimum,
                        terminal: None,
                    };
                    match native_exception {
                        Some(_) => report.native_exceptions.push(issue),
                        None => report.issues.push(issue),
                    }
                }
                terminal_issues(
                    self,
                    platform,
                    appearance,
                    (high, system),
                    &mut report.issues,
                );
            }
        }
        report
    }
}

/// The cell grid's pairs (`WAVE6.md` §6.6), in one appearance under one
/// `(high, system)` model: the 15 ANSI colours that have a minimum on the
/// grid's background at 4.5:1 ([`ContrastClass::SecondaryText`]: every
/// text colour the toolkit supplies, at every contrast), its default text
/// as body text ([`ContrastClass::Text`]), and the cursor's and the
/// selections' text as text on a fill ([`ContrastClass::TextOnFill`]).
/// No [`NativeException`] applies to them.
fn terminal_issues(
    theme: &Theme,
    platform: Platform,
    appearance: Appearance,
    (high, system): (bool, bool),
    issues: &mut Vec<ContrastIssue>,
) {
    use crate::theme::terminal::{measured, terminal};
    use ContrastClass as C;
    let m = measured(theme, platform, appearance, (high, system));
    let style = theme.components.terminal;
    let standard = terminal();
    // The token a colour of the style stands for, or the standard style's.
    let token = |color: Option<crate::theme::Color>, fallback: Option<crate::theme::Color>| {
        [color, fallback]
            .into_iter()
            .flatten()
            .find_map(|c| match c {
                crate::theme::Color::Token(t) => Some(t),
                _ => None,
            })
            .unwrap_or(ColorToken::ControlBackground)
    };
    let background = token(style.background, standard.background);
    let mut check =
        |pair: TerminalPair, fg: Rgba, bg: Rgba, class: C, tokens: (ColorToken, ColorToken)| {
            let ratio = contrast_ratio(fg, bg);
            let minimum = class.minimum(high);
            if ratio + 1e-3 < minimum {
                issues.push(ContrastIssue {
                    native_exception: None,
                    foreground: tokens.0,
                    background: tokens.1,
                    appearance,
                    high_contrast: high,
                    system_contrast: system,
                    class,
                    ratio,
                    minimum,
                    terminal: Some(pair),
                });
            }
        };
    let dark = m.dark();
    for (ansi, color) in crate::protocol::Ansi::ALL.into_iter().zip(m.palette) {
        if !TerminalPair::exempt(ansi, dark) {
            check(
                TerminalPair::Palette(ansi),
                color,
                m.background,
                C::SecondaryText,
                (background, background),
            );
        }
    }
    check(
        TerminalPair::Text,
        m.foreground,
        m.background,
        C::Text,
        (token(style.foreground, standard.foreground), background),
    );
    check(
        TerminalPair::Cursor,
        m.cursor_text,
        m.cursor,
        C::TextOnFill,
        (
            token(style.cursor_text, standard.cursor_text),
            token(style.cursor, standard.cursor),
        ),
    );
    check(
        TerminalPair::Selection,
        m.selected_text,
        m.selection,
        C::TextOnFill,
        (
            token(style.selected_text, standard.selected_text),
            token(style.selection, standard.selection),
        ),
    );
    check(
        TerminalPair::UnfocusedSelection,
        m.unfocused_selected_text,
        m.unfocused_selection,
        C::TextOnFill,
        (
            token(
                style.unfocused_selected_text,
                standard.unfocused_selected_text,
            ),
            token(style.unfocused_selection, standard.unfocused_selection),
        ),
    );
}

/// The `(high, system)` models [`Theme::contrast_report`] checks on
/// `platform`: standard contrast with the ordinary system colours, high
/// contrast with the contrast theme's, and on Windows also high contrast
/// with the ordinary ones (an app asking for more contrast while Windows
/// shows no contrast theme).
pub(crate) fn contrast_models(platform: Platform) -> Vec<(bool, bool)> {
    let mut models = vec![(false, false), (true, true)];
    if platform == Platform::Windows {
        models.push((true, false));
    }
    models
}

impl Theme {
    /// The contrast of `fg` on `bg` as [`Theme::contrast_report`] measures
    /// it on `platform`, in `appearance`, under the `(high, system)` model.
    #[cfg(test)]
    pub(crate) fn measured_contrast(
        &self,
        platform: Platform,
        appearance: Appearance,
        model: (bool, bool),
        fg: ColorToken,
        bg: ColorToken,
    ) -> f64 {
        let (fg, bg) = measured(self, platform, appearance, model, fg, bg);
        contrast_ratio(fg, bg)
    }
}

/// A pair's colours as `theme` shows them on `platform`: system colours at
/// their reference values, the window background over white or black, any
/// other background over the window, and the foreground over its
/// background. `(high, system)`: the theme at high contrast, and the
/// system colours at their contrast-theme values.
fn measured(
    theme: &Theme,
    platform: Platform,
    appearance: Appearance,
    (high, system): (bool, bool),
    fg: ColorToken,
    bg: ColorToken,
) -> (Rgba, Rgba) {
    // A theme whose high-contrast palette is the platform's contrast theme
    // takes it only while one is active (`Theme::resolves_high`): asked for
    // more contrast without one, it draws its standard palette.
    let high = high && (system || !theme.high_contrast_follows_os());
    let concrete = |token: ColorToken| match crate::theme::Color::Token(token)
        .resolve_at(theme, appearance, high)
    {
        ColorValue::System(s) => reference_system_color(platform, s, appearance, system),
        ColorValue::Rgba(c) => c,
    };
    let base = match appearance {
        Appearance::Dark => Rgba::rgb(0, 0, 0),
        _ => Rgba::rgb(255, 255, 255),
    };
    let window = composite(concrete(ColorToken::WindowBackground), base);
    let bg_color = if bg == ColorToken::WindowBackground {
        window
    } else {
        composite(concrete(bg), window)
    };
    (composite(concrete(fg), bg_color), bg_color)
}

/// The native exceptions, by platform. Filled from what the presets
/// measure against [`reference_system_color`]; the test
/// `every_built_in_theme_passes_the_contrast_assertion` checks that each
/// entry is still needed.
const NATIVE_EXCEPTION_TABLE: &[NativeException] = {
    use ColorToken as T;
    use Platform::{Linux, MacOS};
    const MAC_SECONDARY: &str =
        "NSColor.secondaryLabelColor: 3.8-4.0:1 on the light window and content backgrounds";
    const MAC_ACCENT_TEXT: &str = "NSColor.controlAccentColor as text, as AppKit draws accent-coloured labels: 3.4:1 on the window, 4.0:1 on content and 3.1:1 on a group in light; 3.5:1 and 3.0:1 on the window and a group in dark (system blue)";
    const ADW_SECONDARY: &str =
        "libadwaita's .dim-label (55% of the foreground): 3.2:1 on the light backgrounds";
    &[
        exception(MacOS, T::SecondaryLabel, T::WindowBackground, MAC_SECONDARY),
        exception(MacOS, T::SecondaryLabel, T::ControlBackground, MAC_SECONDARY),
        exception(MacOS, T::SecondaryLabel, T::GroupBackground, MAC_SECONDARY),
        exception(
            MacOS,
            T::Link,
            T::WindowBackground,
            "NSColor.linkColor: 4.45:1 on the light window background",
        ),
        exception(
            MacOS,
            T::OnAccent,
            T::Accent,
            "white on the system accent, as AppKit's own default buttons: 4.0:1 light, 3.65:1 dark (system blue)",
        ),
        // WS-9 Phase D (WAVE4B §2.3): AppKit draws accent-coloured text
        // with the accent itself. Measured against the reference colours
        // (system blue on aqua and dark aqua), not only the 4.02:1 on
        // white the design assumed.
        exception(MacOS, T::AccentText, T::WindowBackground, MAC_ACCENT_TEXT),
        exception(MacOS, T::AccentText, T::ControlBackground, MAC_ACCENT_TEXT),
        exception(MacOS, T::AccentText, T::GroupBackground, MAC_ACCENT_TEXT),
        // R5-W19: AppKit draws a field's placeholder in its own colour.
        exception(
            MacOS,
            T::Placeholder,
            T::ControlBackground,
            "NSColor.placeholderTextColor (25% of the label colour): 1.8:1 light, 2.3:1 dark on the control background",
        ),
        exception(Linux, T::SecondaryLabel, T::WindowBackground, ADW_SECONDARY),
        exception(Linux, T::SecondaryLabel, T::ControlBackground, ADW_SECONDARY),
        exception(Linux, T::SecondaryLabel, T::GroupBackground, ADW_SECONDARY),
        exception(
            Linux,
            T::Placeholder,
            T::ControlBackground,
            "libadwaita's entry placeholder (40% of the foreground): 2.85:1 on the light view background",
        ),
        exception(
            Linux,
            T::OnAccent,
            T::Accent,
            "white on accent_bg_color, as libadwaita's suggested-action buttons: 3.77:1 (#3584E4)",
        ),
    ]
};

/// The value a system colour is checked with on `platform`. These are
/// static approximations of what each backend reports at its default
/// accent; the backend resolves the real colour at run time.
///
/// * macOS: [`DefaultMetrics`]' values (aqua and dark aqua); at high
///   contrast, labels, separators and links strengthened the way "Increase
///   contrast" does.
/// * Windows: the WinUI text and stroke colours the Win32 backend reports,
///   with the default accent (#0078D4, its light shade as a fill in dark);
///   at high contrast, the "Aquatic" contrast theme (Windows 11's
///   default), whichever the appearance.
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
            // WS-1D2: dark text on the high-contrast highlight.
            S::TextOnAccent | S::SelectedContentText => Rgba::rgb(0, 0, 0),
            _ => Rgba::rgb(32, 32, 32),
        },
        Platform::Windows => match color {
            S::Label => ad(Rgba::new(0, 0, 0, 228), Rgba::rgb(255, 255, 255)),
            S::SecondaryLabel | S::PlaceholderText => {
                ad(Rgba::new(0, 0, 0, 158), Rgba::new(255, 255, 255, 197))
            }
            S::TertiaryLabel => ad(Rgba::new(0, 0, 0, 114), Rgba::new(255, 255, 255, 135)),
            S::Link => ad(Rgba::rgb(0, 95, 184), Rgba::rgb(153, 235, 255)),
            // Dark: AccentFillColorDefault, the accent's light shade (40%
            // white over #0078D4), which takes black text (R5-W17).
            S::Accent | S::SelectedContentBackground => {
                ad(Rgba::rgb(0, 120, 212), Rgba::rgb(102, 174, 229))
            }
            S::WindowBackground => ad(Rgba::rgb(243, 243, 243), Rgba::rgb(32, 32, 32)),
            S::ControlBackground => ad(Rgba::rgb(255, 255, 255), Rgba::rgb(43, 43, 43)),
            S::Separator => ad(Rgba::new(0, 0, 0, 41), Rgba::new(255, 255, 255, 41)),
            // WS-1D2: white on the accent fill in light, black on its light
            // shade in dark.
            S::TextOnAccent | S::SelectedContentText => {
                ad(Rgba::rgb(255, 255, 255), Rgba::rgb(0, 0, 0))
            }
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
            // WS-1D2: libadwaita's accent_fg_color.
            S::TextOnAccent | S::SelectedContentText => Rgba::rgb(255, 255, 255),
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
