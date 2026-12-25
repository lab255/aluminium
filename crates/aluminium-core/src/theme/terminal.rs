//! The cell grid's colours (`WAVE6.md` §6.6): the standard
//! [`TerminalStyle`], written with tokens only, and its resolved form,
//! [`TerminalColors`], whose 16 ANSI colours are solved from their hues
//! against the grid's own background unless a theme sets them.
//!
//! **Solving.** An ANSI colour the theme leaves `None` starts from a seed
//! in OKLCH (its hue, a chroma, a lightness) and is moved along its
//! lightness, away from the background, until it reads on it: the solver
//! the design kit uses for its status colours (`kit::color_space`'s
//! `ensure_contrast`, which `passing` in `kit/build.rs` applies to every
//! background). The background is the resolved [`TerminalStyle::background`],
//! with system colours at their [`reference_system_color`] values,
//! composited over the window background as [`Theme::contrast_report`]
//! measures it.
//!
//! * The target is 4.5:1 ([`ContrastClass::SecondaryText`]); at high
//!   contrast (the theme's high-contrast colours) it is 7:1, the minimum
//!   [`ContrastClass::Text`] has there, whenever black or white reaches
//!   7:1 on the background (always, for every built-in theme). Otherwise
//!   it stays 4.5:1: a 7:1 that only black or white could reach would turn
//!   every colour into the same grey.
//! * Black (0) on a dark background and bright white (15) on a light one
//!   are not solved (`WAVE6.md` §6.6's table): they keep their seeds, near
//!   black and near white. "Dark" means white contrasts more with the
//!   background than black does, so a light appearance with a dark
//!   background (Windows' contrast themes) is treated as the dark one.
//! * Bright red to bright cyan (9–14) start at least [`BRIGHT_STEP`] of
//!   OKLCH lightness beyond their normal colour, away from the background
//!   (lighter on a dark background, darker on a light one), so the solver,
//!   which only moves away from the background, keeps them beyond it.
//!
//! [`ContrastClass::SecondaryText`]: super::kit::ContrastClass::SecondaryText
//! [`ContrastClass::Text`]: super::kit::ContrastClass::Text
//! [`Theme::contrast_report`]: super::Theme::contrast_report

use super::components::TerminalStyle;
use super::kit::color_space::{self, composite, contrast_ratio, to_oklch, Oklch};
use super::kit::reference_system_color;
use super::{Color, ColorToken as T, Platform, Theme};
use crate::protocol::{Ansi, Appearance, ColorValue, Rgba};

/// The standard cell grid colours: the grid is a content area, so it takes
/// the control background with the label on it; selection is a list's.
///
/// * The cursor is the label colour with the window background on it (the
///   inverse block every terminal draws), not the accent `WAVE6.md` §6.6
///   first named: white on the system accent is 4.0:1 (light) and 3.65:1
///   (dark) on macOS and 3.77:1 under libadwaita, which those platforms'
///   buttons keep as native exceptions, and the cursor's text must read at
///   4.5:1 with none. The label on the window background is checked as
///   body text in every theme (7:1 at high contrast), and a bar or
///   underline cursor in the label colour stands out from the grid's
///   background by as much as its text does. The cursor's text is the
///   window background, not the grid's own: Fluent's control background is
///   a translucent white (6% in dark), which over the label-coloured block
///   would leave the text at 1:1; every preset's window background is
///   opaque.
/// * The focused selection is a focused list's selected row
///   ([`ColorToken::SelectedBackground`](super::ColorToken::SelectedBackground)
///   under [`ColorToken::SelectedLabel`](super::ColorToken::SelectedLabel)).
/// * The unfocused selection is an unfocused list's selected row in the
///   standard table: the pressed wash ([`ColorToken::FillPressed`](super::ColorToken::FillPressed))
///   under the label colour.
/// * The ANSI colours are left `None`: solved (see the module's docs).
#[inline(never)]
pub(super) fn terminal() -> TerminalStyle {
    TerminalStyle {
        background: Some(T::ControlBackground.into()),
        foreground: Some(T::Label.into()),
        cursor: Some(T::Label.into()),
        cursor_text: Some(T::WindowBackground.into()),
        selection: Some(T::SelectedBackground.into()),
        selected_text: Some(T::SelectedLabel.into()),
        unfocused_selection: Some(T::FillPressed.into()),
        unfocused_selected_text: Some(T::Label.into()),
        palette: [None; 16],
    }
}

/// Windows' cell grid selection (W6-J, coordinator ruling): a run of
/// selected text has no accent pill to mark it, as a selected list row
/// does, so Fluent's subtle list fill alone could barely be told from the
/// grid in light. The focused selection is the accent under text on the
/// accent, as Windows' own text selection is; under a contrast theme the
/// backend resolves those to Highlight and HighlightText, the theme's
/// selection pair. The unfocused selection is a neutral wash, WinUI's
/// `ControlStrongFillColorDisabled` (black at 32% in light, white at 25%
/// in dark), about 2.2:1 against the grid's background in both
/// appearances, under the label colour. Theme defaults: an app's theme
/// can set any of them.
pub(super) fn fluent(c: &mut super::Components) {
    let t = &mut c.terminal;
    t.selection = Some(T::Accent.into());
    t.selected_text = Some(T::OnAccent.into());
    t.unfocused_selection = Some(Color::adaptive(
        Rgba::new(0, 0, 0, 81),
        Rgba::new(255, 255, 255, 63),
    ));
}

/// How far a bright colour (9–14) starts beyond its normal one, in OKLCH
/// lightness, away from the background.
pub(crate) const BRIGHT_STEP: f64 = 0.08;

/// The ANSI colours' seeds in OKLCH, by index: lightness, chroma, hue.
/// Black and white are near the ends of the lightness range; the greys (7
/// and 8) have no chroma. The hues are the usual terminal ones (red near
/// the kit's danger hue, green its success hue, blue its info hue).
const SEEDS: [Oklch; 16] = {
    const fn seed(l: f64, c: f64, h: f64) -> Oklch {
        Oklch { l, c, h }
    }
    const NORMAL: (f64, f64) = (0.62, 0.17);
    const BRIGHT: (f64, f64) = (0.74, 0.16);
    const RED: f64 = 27.0;
    const GREEN: f64 = 145.0;
    const YELLOW: f64 = 95.0;
    const BLUE: f64 = 255.0;
    const MAGENTA: f64 = 330.0;
    const CYAN: f64 = 205.0;
    [
        seed(0.20, 0.0, 0.0),
        seed(NORMAL.0, NORMAL.1, RED),
        seed(NORMAL.0, NORMAL.1, GREEN),
        seed(NORMAL.0, NORMAL.1, YELLOW),
        seed(NORMAL.0, NORMAL.1, BLUE),
        seed(NORMAL.0, NORMAL.1, MAGENTA),
        seed(NORMAL.0, NORMAL.1, CYAN),
        seed(0.82, 0.0, 0.0),
        seed(0.42, 0.0, 0.0),
        seed(BRIGHT.0, BRIGHT.1, RED),
        seed(BRIGHT.0, BRIGHT.1, GREEN),
        seed(BRIGHT.0, BRIGHT.1, YELLOW),
        seed(BRIGHT.0, BRIGHT.1, BLUE),
        seed(BRIGHT.0, BRIGHT.1, MAGENTA),
        seed(BRIGHT.0, BRIGHT.1, CYAN),
        seed(0.97, 0.0, 0.0),
    ]
};

/// A grid's colours resolved for one appearance and contrast: the reserved
/// paints' colours as the backend receives them (system colours stay
/// system colours) and the 16 ANSI colours, concrete.
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct TerminalColors {
    /// The grid's fill: the backend fills the grid with it, translucent
    /// or not.
    pub background: ColorValue,
    /// The grid's background as the text on it sees it: `background`
    /// itself when it is opaque or a system colour, else `background`
    /// composited over the window background (system colours at their
    /// [`reference_system_color`] values, as [`Theme::contrast_report`]
    /// measures it). The painter uses it wherever the background becomes
    /// a foreground (inverse, hidden) or a contrast reference (dim,
    /// minimum contrast): a translucent background as text would be
    /// composited over whatever the backend draws it on, not over the
    /// grid (Fluent's control background is 70% white in light and 6% in
    /// dark, so inverse text on the label-coloured block was grey or
    /// invisible).
    pub opaque_background: ColorValue,
    /// The grid's background, concrete and opaque, as
    /// [`Theme::contrast_report`] measures it: composited over the window
    /// background, system colours at their [`reference_system_color`]
    /// values. A translucent cell background is composited over it.
    pub measured_background: Rgba,
    /// The default text colour, concrete and opaque, composited over
    /// [`TerminalColors::measured_background`]. What dim and minimum
    /// contrast compute with when the default text is a system colour on
    /// a grid whose background is not one (Fluent's label on its
    /// translucent control background): a system colour's placeholder is
    /// light appearance's, black for the label.
    pub measured_foreground: Rgba,
    pub foreground: ColorValue,
    pub cursor: ColorValue,
    pub cursor_text: ColorValue,
    pub selection: ColorValue,
    pub selected_text: ColorValue,
    pub unfocused_selection: ColorValue,
    pub unfocused_selected_text: ColorValue,
    /// The 16 ANSI colours, concrete.
    pub palette: [Rgba; 16],
}

/// A pair of a cell grid's colours that [`Theme::contrast_report`] checks
/// (`WAVE6.md` §6.6), named in a [`ContrastIssue`](super::ContrastIssue).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum TerminalPair {
    /// An ANSI colour on the grid's background.
    Palette(Ansi),
    /// The default text on the grid's background.
    Text,
    /// The cursor's text on the cursor.
    Cursor,
    /// Selected text on the selection while the grid has focus.
    Selection,
    /// Selected text on the selection while it does not.
    UnfocusedSelection,
}

impl std::fmt::Display for TerminalPair {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TerminalPair::Palette(ansi) => write!(f, "the cell grid's {ansi:?} on its background"),
            TerminalPair::Text => f.write_str("the cell grid's text on its background"),
            TerminalPair::Cursor => f.write_str("the cell grid's cursor text on the cursor"),
            TerminalPair::Selection => f.write_str("the cell grid's selected text"),
            TerminalPair::UnfocusedSelection => {
                f.write_str("the cell grid's selected text while unfocused")
            }
        }
    }
}

impl TerminalPair {
    /// Whether `ansi` has no minimum on a background that is dark (`true`)
    /// or light: black on a dark one, bright white on a light one.
    pub fn exempt(ansi: Ansi, dark_background: bool) -> bool {
        matches!(
            (ansi, dark_background),
            (Ansi::Black, true) | (Ansi::BrightWhite, false)
        )
    }
}

impl Theme {
    /// This theme's cell grid colours ([`Components::terminal`](super::Components::terminal))
    /// in `appearance`, with `increase_contrast` standing for the
    /// platform's contrast setting (as [`Theme::resolve_with`]).
    /// `platform` gives system colours their reference values
    /// ([`reference_system_color`]) for the ANSI colours' solver; the
    /// reserved colours keep system colours for the backend to resolve.
    ///
    /// A reserved colour the style leaves `None` takes the standard
    /// style's token. An ANSI colour the style sets is used as given
    /// (resolved, and composited over the background if translucent); one
    /// it leaves `None` is solved (see `theme/terminal.rs`).
    pub fn terminal_colors(
        &self,
        platform: Platform,
        appearance: Appearance,
        increase_contrast: bool,
    ) -> TerminalColors {
        let high = self.resolves_high(increase_contrast);
        let style = self.components.terminal;
        let standard = terminal();
        let value = |color: Option<Color>, fallback: Option<Color>| {
            color
                .or(fallback)
                .unwrap_or(Color::Rgba(Rgba::rgb(0, 0, 0)))
                .resolve_at(self, appearance, high)
        };
        let measured = measure(self, platform, appearance, high, increase_contrast);
        let background = value(style.background, standard.background);
        let opaque_background = match background {
            ColorValue::Rgba(c) if c.a < 255 => ColorValue::Rgba(measured.background),
            other => other,
        };
        TerminalColors {
            background,
            opaque_background,
            measured_background: measured.background,
            measured_foreground: measured.foreground,
            foreground: value(style.foreground, standard.foreground),
            cursor: value(style.cursor, standard.cursor),
            cursor_text: value(style.cursor_text, standard.cursor_text),
            selection: value(style.selection, standard.selection),
            selected_text: value(style.selected_text, standard.selected_text),
            unfocused_selection: value(style.unfocused_selection, standard.unfocused_selection),
            unfocused_selected_text: value(
                style.unfocused_selected_text,
                standard.unfocused_selected_text,
            ),
            palette: measured.palette,
        }
    }
}

/// A grid's colours as [`Theme::contrast_report`] measures them: every
/// colour concrete and opaque, each composited over what it sits on (the
/// background over the window, the window over white or black, text over
/// its fill).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Measured {
    pub background: Rgba,
    pub foreground: Rgba,
    pub cursor: Rgba,
    pub cursor_text: Rgba,
    pub selection: Rgba,
    pub selected_text: Rgba,
    pub unfocused_selection: Rgba,
    pub unfocused_selected_text: Rgba,
    pub palette: [Rgba; 16],
}

impl Measured {
    /// Whether the background is dark: white contrasts more with it than
    /// black does.
    pub(crate) fn dark(&self) -> bool {
        is_dark(self.background)
    }
}

fn is_dark(background: Rgba) -> bool {
    contrast_ratio(Rgba::rgb(255, 255, 255), background)
        > contrast_ratio(Rgba::rgb(0, 0, 0), background)
}

/// [`Measured`] under one of [`Theme::contrast_report`]'s `(high, system)`
/// models: the theme at high contrast, and system colours at their
/// contrast-theme values. As for the other pairs, a theme whose
/// high-contrast palette is the platform's contrast theme takes it only
/// while one is active.
pub(crate) fn measured(
    theme: &Theme,
    platform: Platform,
    appearance: Appearance,
    (high, system): (bool, bool),
) -> Measured {
    let high = high && (system || !theme.high_contrast_follows_os());
    measure(theme, platform, appearance, high, system)
}

/// `high`: the theme's high-contrast colours; `system`: system colours at
/// their contrast-theme values.
fn measure(
    theme: &Theme,
    platform: Platform,
    appearance: Appearance,
    high: bool,
    system: bool,
) -> Measured {
    let style = theme.components.terminal;
    let standard = terminal();
    let concrete = |color: Color| match color.resolve_at(theme, appearance, high) {
        ColorValue::System(s) => reference_system_color(platform, s, appearance, system),
        ColorValue::Rgba(c) => c,
    };
    let pick = |color: Option<Color>, fallback: Option<Color>| {
        concrete(
            color
                .or(fallback)
                .unwrap_or(Color::Rgba(Rgba::rgb(0, 0, 0))),
        )
    };
    let base = match appearance {
        Appearance::Dark => Rgba::rgb(0, 0, 0),
        _ => Rgba::rgb(255, 255, 255),
    };
    let window = composite(concrete(T::WindowBackground.into()), base);
    let background = composite(pick(style.background, standard.background), window);
    let over = |color: Option<Color>, fallback: Option<Color>, under: Rgba| {
        composite(pick(color, fallback), under)
    };
    let cursor = over(style.cursor, standard.cursor, background);
    let selection = over(style.selection, standard.selection, background);
    let unfocused_selection = over(
        style.unfocused_selection,
        standard.unfocused_selection,
        background,
    );
    let target = minimum(background, high);
    let mut palette = solve_palette(background, target);
    for (entry, set) in palette.iter_mut().zip(style.palette) {
        if let Some(color) = set {
            *entry = composite(concrete(color), background);
        }
    }
    Measured {
        background,
        foreground: over(style.foreground, standard.foreground, background),
        cursor,
        cursor_text: over(style.cursor_text, standard.cursor_text, cursor),
        selection,
        selected_text: over(style.selected_text, standard.selected_text, selection),
        unfocused_selection,
        unfocused_selected_text: over(
            style.unfocused_selected_text,
            standard.unfocused_selected_text,
            unfocused_selection,
        ),
        palette,
    }
}

/// The solver's target on `background`: 4.5:1, or 7:1 at high contrast
/// when black or white reaches it.
fn minimum(background: Rgba, high: bool) -> f64 {
    let reachable = contrast_ratio(Rgba::rgb(255, 255, 255), background)
        .max(contrast_ratio(Rgba::rgb(0, 0, 0), background));
    if high && reachable >= 7.0 {
        7.0
    } else {
        4.5
    }
}

/// The 16 ANSI colours solved against the opaque `background` at
/// `minimum` (see the module's docs).
///
/// Kept for the last few `(background, minimum)` pairs on this thread
/// (W6-P): every contrast report solves the palette for each appearance
/// and model, over the same handful of backgrounds, and a solve is 15
/// contrast searches. The list holds at most [`SOLVED_KEPT`] entries.
fn solve_palette(background: Rgba, minimum: f64) -> [Rgba; 16] {
    let key = (background, minimum.to_bits());
    let kept = SOLVED.with(|s| {
        let mut s = s.borrow_mut();
        let i = s.iter().position(|e| (e.0, e.1) == key)?;
        let entry = s.remove(i);
        s.insert(0, entry);
        Some(entry.2)
    });
    if let Some(palette) = kept {
        return palette;
    }
    let palette = solve_palette_now(background, minimum);
    SOLVED.with(|s| {
        let mut s = s.borrow_mut();
        s.insert(0, (key.0, key.1, palette));
        s.truncate(SOLVED_KEPT);
    });
    palette
}

thread_local! {
    /// [`solve_palette`]'s kept palettes, most recently used first: the
    /// background, the minimum's bits and the palette.
    static SOLVED: std::cell::RefCell<Vec<(Rgba, u64, [Rgba; 16])>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// How many solved palettes [`solve_palette`] keeps per thread: a report
/// needs at most six (two appearances, three models), and a playground
/// shows two kits at once.
const SOLVED_KEPT: usize = 16;

/// [`solve_palette`], always solving.
fn solve_palette_now(background: Rgba, minimum: f64) -> [Rgba; 16] {
    let dark = is_dark(background);
    let solve = |seed: Oklch| color_space::ensure_contrast(seed, background, minimum);
    let mut palette = [Rgba::rgb(0, 0, 0); 16];
    for (index, ansi) in Ansi::ALL.into_iter().enumerate() {
        let seed = SEEDS[index];
        palette[index] = if TerminalPair::exempt(ansi, dark) {
            color_space::to_rgba(seed)
        } else if (9..=14).contains(&index) {
            // Beyond the normal colour, away from the background.
            let normal = to_oklch(palette[index - 8]).l;
            let l = if dark {
                seed.l.max(normal + BRIGHT_STEP)
            } else {
                seed.l.min(normal - BRIGHT_STEP)
            };
            solve(seed.with_l(l))
        } else {
            solve(seed)
        };
    }
    palette
}

/// The colour of `index` in the 256-colour palette: 0–15 from `palette`;
/// 16–231 the standard xterm 6 × 6 × 6 cube (each channel one of 0, 95,
/// 135, 175, 215, 255; index 16 + 36 r + 6 g + b); 232–255 the 24-step
/// grey ramp, 8 + 10 i. Indexes 16–255 are the app's colours, shown as
/// given (`WAVE6.md` §6.6).
pub fn indexed_color(index: u8, palette: &[Rgba; 16]) -> Rgba {
    const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    match index {
        0..=15 => palette[usize::from(index)],
        16..=231 => {
            let i = index - 16;
            Rgba::rgb(
                LEVELS[usize::from(i / 36)],
                LEVELS[usize::from(i / 6 % 6)],
                LEVELS[usize::from(i % 6)],
            )
        }
        _ => {
            let grey = 8 + 10 * (index - 232);
            Rgba::rgb(grey, grey, grey)
        }
    }
}

/// `fg` moved along its OKLCH lightness, away from `bg`, keeping its hue
/// and as much of its chroma as the gamut allows, until it has at least
/// `minimum` contrast on `bg`; unchanged if it already has. A translucent
/// `fg` is measured over `bg` (and returned opaque if it has to move); `bg`
/// is taken as opaque. If even black or white cannot reach `minimum`, the
/// end with the most contrast is returned. For a cell grid's
/// `.minimum_contrast(AtLeast(x))` (`WAVE6.md` §6.3).
pub fn ensure_contrast(fg: Rgba, bg: Rgba, minimum: f64) -> Rgba {
    let bg = Rgba::rgb(bg.r, bg.g, bg.b);
    let shown = composite(fg, bg);
    if contrast_ratio(shown, bg) >= minimum {
        return fg;
    }
    color_space::ensure_contrast(to_oklch(shown), bg, minimum)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::kit::{built_in_kits, ContrastIssue};
    use crate::theme::ColorToken;

    const PLATFORMS: [Platform; 3] = [Platform::MacOS, Platform::Windows, Platform::Linux];
    const MODELS: [(bool, bool); 3] = [(false, false), (true, true), (true, false)];
    const APPEARANCES: [Appearance; 2] = [Appearance::Light, Appearance::Dark];

    /// Every built-in theme with the platforms it is checked on: each
    /// platform's preset ([`Theme::for_platform`]) and the named presets on
    /// their own platform, and the built-in kits and the Aluminium preset
    /// on every platform. Made one at a time: a debug build's test thread
    /// overflows holding them all.
    fn each_built_in_theme(mut check: impl FnMut(&Theme, Platform)) {
        for platform in PLATFORMS {
            check(&Theme::for_platform(platform), platform);
            check(&Theme::aluminium(), platform);
            for kit in built_in_kits() {
                check(&kit.build_for(platform), platform);
            }
        }
        check(&Theme::macos(), Platform::MacOS);
        check(&Theme::fluent(), Platform::Windows);
        check(&Theme::adwaita(), Platform::Linux);
    }

    fn terminal_issues(theme: &Theme, platform: Platform) -> Vec<ContrastIssue> {
        theme
            .contrast_issues(platform)
            .into_iter()
            .filter(|issue| issue.terminal.is_some())
            .collect()
    }

    fn luminance(c: Rgba) -> f64 {
        color_space::luminance(c)
    }

    /// Acceptance (`WAVE6.md` §6.6, §1.3 rule 4): every built-in theme's
    /// cell grid colours pass `contrast_issues`, in light and dark, at
    /// standard and high contrast, on every platform.
    #[test]
    fn every_built_in_theme_has_no_terminal_contrast_issue() {
        each_built_in_theme(|theme, platform| {
            let issues = terminal_issues(theme, platform);
            assert!(
                issues.is_empty(),
                "{} on {platform:?}:\n{}",
                theme.name,
                issues
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("\n")
            );
        });
    }

    /// §6.6's rules for the solved palette, in every model the contrast
    /// report checks: only black on a dark background and bright white on
    /// a light one fall below 4.5:1; the greys meet it in both
    /// appearances; at high contrast the solved colours reach 7:1; bright
    /// colours are lighter than their normal ones on a dark background and
    /// darker on a light one; black stays near black and white near white.
    #[test]
    fn the_solved_palette_follows_the_rules() {
        each_built_in_theme(|theme, platform| {
            for model in MODELS {
                for appearance in APPEARANCES {
                    let m = measured(theme, platform, appearance, model);
                    let at = format!("{} on {platform:?}, {appearance:?}, {model:?}", theme.name);
                    let dark = m.dark();
                    let high = model.0 && (model.1 || !theme.high_contrast_follows_os());
                    let target = if high { 7.0 } else { 4.5 };
                    for (index, ansi) in Ansi::ALL.into_iter().enumerate() {
                        let ratio = contrast_ratio(m.palette[index], m.background);
                        if TerminalPair::exempt(ansi, dark) {
                            assert!(ratio < 4.5, "{ansi:?} should be the exempt one: {at}");
                        } else {
                            assert!(ratio >= target, "{ansi:?} is {ratio:.2}:1: {at}");
                        }
                    }
                    for normal in 1..=6 {
                        let (n, b) = (m.palette[normal], m.palette[normal + 8]);
                        if dark {
                            assert!(luminance(b) > luminance(n), "{normal}: {at}");
                        } else {
                            assert!(luminance(b) < luminance(n), "{normal}: {at}");
                        }
                    }
                    assert!(to_oklch(m.palette[0]).l <= 0.3, "black: {at}");
                    assert!(to_oklch(m.palette[15]).l >= 0.9, "bright white: {at}");
                    for grey in [0, 7, 8, 15] {
                        assert!(to_oklch(m.palette[grey]).c < 0.01, "{grey}: {at}");
                    }
                }
            }
        });
    }

    /// The public resolution follows the platform's contrast setting the
    /// way other colours do: the presets follow the system, so asked for
    /// more contrast their solved colours reach 7:1.
    #[test]
    fn terminal_colors_follow_the_contrast_setting() {
        for platform in PLATFORMS {
            let theme = Theme::for_platform(platform);
            for appearance in APPEARANCES {
                for (increase, minimum) in [(false, 4.5), (true, 7.0)] {
                    let colors = theme.terminal_colors(platform, appearance, increase);
                    let m = measure(&theme, platform, appearance, increase, increase);
                    assert_eq!(colors.palette, m.palette);
                    for (index, ansi) in Ansi::ALL.into_iter().enumerate() {
                        if !TerminalPair::exempt(ansi, m.dark()) {
                            let ratio = contrast_ratio(colors.palette[index], m.background);
                            assert!(ratio >= minimum, "{platform:?} {appearance:?} {ansi:?}");
                        }
                    }
                }
            }
        }
    }

    /// The standard style is written with tokens only, and the reserved
    /// colours reach the backend as the theme resolves those tokens
    /// (system colours stay system colours).
    #[test]
    fn the_standard_style_is_tokens_and_resolves_through_the_theme() {
        let style = crate::theme::Components::standard().terminal;
        assert_eq!(style, terminal());
        for color in [
            style.background,
            style.foreground,
            style.cursor,
            style.cursor_text,
            style.selection,
            style.selected_text,
            style.unfocused_selection,
            style.unfocused_selected_text,
        ] {
            assert!(matches!(color, Some(Color::Token(_))), "{color:?}");
        }
        assert_eq!(style.palette, [None; 16]);
        let theme = Theme::macos();
        for appearance in APPEARANCES {
            let colors = theme.terminal_colors(Platform::MacOS, appearance, false);
            let resolve = |token: ColorToken| theme.resolve(token, appearance);
            assert_eq!(colors.background, resolve(ColorToken::ControlBackground));
            assert_eq!(colors.foreground, resolve(ColorToken::Label));
            assert_eq!(colors.cursor, resolve(ColorToken::Label));
            assert_eq!(colors.cursor_text, resolve(ColorToken::WindowBackground));
            assert_eq!(colors.selection, resolve(ColorToken::SelectedBackground));
            assert_eq!(colors.selected_text, resolve(ColorToken::SelectedLabel));
            assert_eq!(colors.unfocused_selection, resolve(ColorToken::FillPressed));
            assert_eq!(colors.unfocused_selected_text, resolve(ColorToken::Label));
        }
    }

    /// A palette entry a theme sets is used as given: an `Rgba` exactly,
    /// a token as the theme resolves it. The others are still solved.
    #[test]
    fn a_palette_entry_set_by_a_theme_is_used_as_given() {
        let mut theme = Theme::macos();
        let given = Rgba::rgb(0x12, 0x34, 0x56);
        theme.components.terminal.palette[4] = Some(given.into());
        theme.components.terminal.palette[1] = Some(ColorToken::Danger.into());
        let solved = Theme::macos().terminal_colors(Platform::MacOS, Appearance::Light, false);
        for appearance in APPEARANCES {
            let colors = theme.terminal_colors(Platform::MacOS, appearance, false);
            assert_eq!(colors.palette[4], given);
            let danger = match theme.resolve(ColorToken::Danger, appearance) {
                ColorValue::System(s) => {
                    reference_system_color(Platform::MacOS, s, appearance, false)
                }
                ColorValue::Rgba(c) => c,
            };
            assert_eq!(colors.palette[1], danger);
            if appearance == Appearance::Light {
                assert_eq!(colors.palette[2], solved.palette[2]);
            }
        }
    }

    /// The contrast report catches a theme whose grid palette is broken:
    /// green set to the grid's own background.
    #[test]
    fn contrast_issues_catch_a_broken_terminal_palette() {
        let mut theme = Theme::macos();
        theme.components.terminal.palette[2] = Some(ColorToken::ControlBackground.into());
        let issues = terminal_issues(&theme, Platform::MacOS);
        for appearance in APPEARANCES {
            assert!(
                issues.iter().any(|issue| issue.appearance == appearance
                    && issue.terminal == Some(TerminalPair::Palette(Ansi::Green))
                    && issue.foreground == ColorToken::ControlBackground
                    && issue.background == ColorToken::ControlBackground
                    && issue.ratio < 1.01),
                "{appearance:?}: {issues:?}"
            );
        }
        assert!(issues
            .iter()
            .all(|issue| issue.terminal == Some(TerminalPair::Palette(Ansi::Green))));
        assert!(issues[0]
            .to_string()
            .starts_with("the cell grid's Green on its background"));
        // An exempt entry is never reported, however it is set.
        let mut theme = Theme::macos();
        theme.components.terminal.palette[0] = Some(ColorToken::ControlBackground.into());
        theme.components.terminal.palette[15] = Some(ColorToken::ControlBackground.into());
        let issues = terminal_issues(&theme, Platform::MacOS);
        assert_eq!(
            issues
                .iter()
                .map(|i| (i.terminal, i.appearance))
                .collect::<Vec<_>>(),
            [
                (Some(TerminalPair::Palette(Ansi::Black)), Appearance::Light),
                (
                    Some(TerminalPair::Palette(Ansi::BrightWhite)),
                    Appearance::Dark
                ),
            ]
            .repeat(2),
        );
    }

    /// The reserved pairs are checked too: selected text the colour of the
    /// selection is caught, and no native exception waives it.
    #[test]
    fn contrast_issues_catch_unreadable_reserved_pairs() {
        let mut theme = Theme::macos();
        theme.components.terminal.cursor_text = Some(ColorToken::Label.into());
        theme.components.terminal.unfocused_selected_text = Some(ColorToken::FillPressed.into());
        let report = theme.contrast_report(Platform::MacOS);
        let pairs: Vec<_> = report.issues.iter().filter_map(|i| i.terminal).collect();
        assert!(pairs.contains(&TerminalPair::Cursor), "{pairs:?}");
        assert!(
            pairs.contains(&TerminalPair::UnfocusedSelection),
            "{pairs:?}"
        );
        assert!(report
            .native_exceptions
            .iter()
            .all(|i| i.terminal.is_none()));
    }

    /// Every built-in theme in light and dark, at standard contrast and
    /// asking for more (a contrast theme's colours for system colours):
    /// the theme, its platform, the appearance, whether more contrast was
    /// asked for, its resolved colours, the grid's background as measured
    /// (opaque, over the window) and a concrete value for any colour.
    fn each_grid(mut check: impl FnMut(&str, &TerminalColors, Rgba, &dyn Fn(ColorValue) -> Rgba)) {
        each_built_in_theme(|theme, platform| {
            for appearance in APPEARANCES {
                for increase in [false, true] {
                    let colors = theme.terminal_colors(platform, appearance, increase);
                    let high = theme.resolves_high(increase);
                    let grid = measure(theme, platform, appearance, high, increase).background;
                    let concrete = |v: ColorValue| match v {
                        ColorValue::System(s) => {
                            reference_system_color(platform, s, appearance, increase)
                        }
                        ColorValue::Rgba(c) => c,
                    };
                    let at = format!(
                        "{} on {platform:?}, {appearance:?}, more contrast {increase}",
                        theme.name
                    );
                    check(&at, &colors, grid, &concrete);
                }
            }
        });
    }

    /// Inverse text with the default colours is the grid's background on
    /// the text colour, and reads at 4.5:1 or better once each is
    /// composited over what it sits on; hidden text, composited, is
    /// exactly what is behind it (W6-J: Fluent's control background is
    /// translucent, so as a foreground it left inverse text grey in light
    /// and invisible in dark, and hidden text faintly visible).
    #[test]
    fn inverse_text_reads_and_hidden_text_is_what_is_behind_it() {
        use crate::cells::paint::Painter;
        use crate::protocol::CellStyle;
        each_grid(|at, colors, grid, concrete| {
            let painter = Painter::new(*colors);
            let inverse = painter.paint(&CellStyle::new().inverse());
            let block = composite(concrete(inverse.background.expect("a block")), grid);
            let text = composite(concrete(inverse.foreground), block);
            let ratio = contrast_ratio(text, block);
            assert!(ratio >= 4.5, "inverse text is {ratio:.2}:1: {at}");
            for style in [
                CellStyle::new(),
                CellStyle::new().background(Ansi::Red),
                CellStyle::new().background(Rgba::new(200, 40, 40, 100)),
                CellStyle::new().foreground(Ansi::Green).inverse(),
            ] {
                let paint = painter.paint(&style.hidden());
                let behind = match paint.background {
                    Some(bg) => composite(concrete(bg), grid),
                    None => grid,
                };
                assert_eq!(
                    composite(concrete(paint.foreground), behind),
                    behind,
                    "hidden text shows in {style:?}: {at}"
                );
            }
        });
    }

    /// Dim text mixes with, and a minimum contrast is measured against,
    /// the grid's opaque background, not a translucent token's colour
    /// channels (W6-J). Grids whose background is a system colour use its
    /// placeholder there, as before (only the backend knows its value).
    #[test]
    fn dim_and_minimum_contrast_use_the_opaque_background() {
        use crate::cells::options::MinimumContrast;
        use crate::cells::paint::Painter;
        use crate::protocol::CellStyle;
        each_grid(|at, colors, grid, concrete| {
            if matches!(colors.background, ColorValue::System(_)) {
                return;
            }
            let mut painter = Painter::new(*colors);
            let red = colors.palette[1];
            let dim = painter.paint(&CellStyle::new().foreground(Ansi::Red).dim());
            let half =
                |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * 0.5).round() as u8;
            assert_eq!(
                dim.foreground,
                ColorValue::Rgba(Rgba::new(
                    half(red.r, grid.r),
                    half(red.g, grid.g),
                    half(red.b, grid.b),
                    red.a
                )),
                "{at}"
            );
            // Dim default text sits between the text and the background,
            // and still reads (W6-J: Fluent's system label colour mixed
            // as its black placeholder left dim text near black on the
            // dark grid).
            let text = composite(concrete(colors.foreground), grid);
            let dim = painter.paint(&CellStyle::new().dim());
            let dim = composite(concrete(dim.foreground), grid);
            let (full, dimmed) = (contrast_ratio(text, grid), contrast_ratio(dim, grid));
            assert!(
                dimmed >= 2.5 && dimmed < full,
                "dim text is {dimmed:.2}:1, the text {full:.2}:1: {at}"
            );
            painter.minimum_contrast = MinimumContrast::AtLeast(4.5);
            for given in [grid, Rgba::rgb(128, 128, 128)] {
                let paint = painter.paint(&CellStyle::new().foreground(given));
                let shown = composite(paint.foreground.placeholder_rgba(), grid);
                let ratio = contrast_ratio(shown, grid);
                assert!(ratio >= 4.5 - 1e-3, "{given:?} moved to {ratio:.2}:1: {at}");
            }
        });
    }

    /// Windows' grid selection (W6-J ruling): the accent under text on the
    /// accent while focused, a neutral wash clearly visible against the
    /// grid while not, and under a contrast theme the theme's own
    /// selection pair. The other presets and the kits keep the standard
    /// style.
    #[test]
    fn the_windows_selection_is_the_accent_and_others_keep_the_standard() {
        for theme in [Theme::fluent(), Theme::for_platform(Platform::Windows)] {
            let t = theme.components.terminal;
            assert_eq!(t.selection, Some(ColorToken::Accent.into()));
            assert_eq!(t.selected_text, Some(ColorToken::OnAccent.into()));
            for appearance in APPEARANCES {
                let m = measure(&theme, Platform::Windows, appearance, false, false);
                let ratio = contrast_ratio(m.unfocused_selection, m.background);
                assert!(ratio >= 2.0, "{appearance:?}: {ratio:.2}:1");
                println!(
                    "{} {appearance:?}: unfocused selection {:?} on the grid {:?} is {ratio:.2}:1, \
                     its text {:.2}:1; focused selection {:?}, its text {:.2}:1",
                    theme.name,
                    m.unfocused_selection,
                    m.background,
                    contrast_ratio(m.unfocused_selected_text, m.unfocused_selection),
                    m.selection,
                    contrast_ratio(m.selected_text, m.selection),
                );
                // A contrast theme: Highlight under HighlightText.
                let hc = |s| reference_system_color(Platform::Windows, s, appearance, true);
                let m = measure(&theme, Platform::Windows, appearance, true, true);
                use crate::protocol::SystemColor as S;
                assert_eq!(
                    m.selection,
                    hc(S::SelectedContentBackground),
                    "{appearance:?}"
                );
                assert_eq!(
                    m.selected_text,
                    hc(S::SelectedContentText),
                    "{appearance:?}"
                );
            }
        }
        let standard = terminal();
        for theme in [Theme::macos(), Theme::adwaita(), Theme::aluminium()] {
            assert_eq!(theme.components.terminal, standard, "{}", theme.name);
        }
        for platform in PLATFORMS {
            for kit in built_in_kits() {
                let theme = kit.build_for(platform);
                assert_eq!(theme.components.terminal, standard, "{}", theme.name);
            }
        }
    }

    #[test]
    fn indexed_colors_are_the_xterm_cube_and_ramp() {
        let palette: [Rgba; 16] = std::array::from_fn(|i| Rgba::rgb(i as u8, 1, 2));
        for i in 0..16u8 {
            assert_eq!(indexed_color(i, &palette), palette[usize::from(i)]);
        }
        assert_eq!(indexed_color(16, &palette), Rgba::rgb(0, 0, 0));
        assert_eq!(indexed_color(21, &palette), Rgba::rgb(0, 0, 255));
        assert_eq!(indexed_color(46, &palette), Rgba::rgb(0, 255, 0));
        assert_eq!(indexed_color(196, &palette), Rgba::rgb(255, 0, 0));
        assert_eq!(indexed_color(226, &palette), Rgba::rgb(255, 255, 0));
        assert_eq!(indexed_color(231, &palette), Rgba::rgb(255, 255, 255));
        // 16 + 36·1 + 6·2 + 3: levels 95, 135, 175.
        assert_eq!(indexed_color(67, &palette), Rgba::rgb(95, 135, 175));
        assert_eq!(indexed_color(232, &palette), Rgba::rgb(8, 8, 8));
        assert_eq!(indexed_color(244, &palette), Rgba::rgb(128, 128, 128));
        assert_eq!(indexed_color(255, &palette), Rgba::rgb(238, 238, 238));
    }

    #[test]
    fn ensure_contrast_raises_a_dark_blue_and_keeps_a_passing_pair() {
        let black = Rgba::rgb(0, 0, 0);
        let navy = Rgba::rgb(0, 0, 139);
        assert!(contrast_ratio(navy, black) < 4.5);
        let raised = ensure_contrast(navy, black, 4.5);
        assert!(contrast_ratio(raised, black) >= 4.5, "{raised:?}");
        assert!(luminance(raised) > luminance(navy));
        // Still blue: its hue is kept.
        let (before, after) = (to_oklch(navy), to_oklch(raised));
        assert!((before.h - after.h).abs() < 5.0, "{before:?} → {after:?}");
        assert!(raised.b > raised.r && raised.b > raised.g, "{raised:?}");
        // On white, the same blue already passes and is returned as is.
        let white = Rgba::rgb(255, 255, 255);
        assert_eq!(ensure_contrast(navy, white, 4.5), navy);
        // A translucent colour that passes over its background stays so.
        let ink = Rgba::new(255, 255, 255, 230);
        assert_eq!(ensure_contrast(ink, black, 4.5), ink);
        // Asked for more than black or white can give: the end.
        assert_eq!(ensure_contrast(navy, black, 30.0), Rgba::rgb(255, 255, 255));
        // Nonsense never panics.
        let _ = ensure_contrast(navy, black, f64::NAN);
    }

    /// A kept palette is the one a fresh solve gives, for every background
    /// and minimum, however the list turns over; and the list stays bounded.
    #[test]
    fn kept_palettes_equal_fresh_solves() {
        let backgrounds: Vec<Rgba> = (0..=255u8)
            .step_by(15)
            .flat_map(|v| [Rgba::rgb(v, v, v), Rgba::rgb(v, 40, 255 - v)])
            .collect();
        for round in 0..2 {
            for &background in &backgrounds {
                for minimum in [3.0, 4.5, 7.0] {
                    let fresh = solve_palette_now(background, minimum);
                    // A miss, then a hit.
                    for _ in 0..2 {
                        assert_eq!(
                            solve_palette(background, minimum),
                            fresh,
                            "{background:?} at {minimum}, round {round}"
                        );
                    }
                }
            }
        }
        // The most recent pair is kept, the oldest are gone, and the
        // list is bounded.
        solve_palette(Rgba::rgb(1, 2, 3), 4.5);
        let kept = |bg: Rgba, min: f64| {
            SOLVED.with(|s| {
                s.borrow()
                    .iter()
                    .any(|e| (e.0, e.1) == (bg, f64::to_bits(min)))
            })
        };
        assert!(kept(Rgba::rgb(1, 2, 3), 4.5));
        assert!(!kept(backgrounds[0], 3.0));
        assert_eq!(SOLVED.with(|s| s.borrow().len()), SOLVED_KEPT);
    }
}
