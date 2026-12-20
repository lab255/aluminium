//! Colours as apps write them ([`Color`]) and the theme's semantic colour
//! roles ([`ColorToken`], [`Palette`]).

use super::Theme;
use crate::protocol::{Appearance, ColorValue, Rgba, SystemColor};

/// A semantic colour role, resolved through the current [`Theme`].
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum ColorToken {
    /// Primary text.
    Label,
    /// Secondary text: captions, subtitles.
    SecondaryLabel,
    /// Tertiary text: placeholders, de-emphasised or disabled text.
    TertiaryLabel,
    /// The accent colour: prominent buttons, selection, links.
    Accent,
    /// Text and glyphs drawn on top of [`ColorToken::Accent`].
    OnAccent,
    /// The window's background.
    WindowBackground,
    /// The background of controls and content areas.
    ControlBackground,
    /// The background of raised surfaces: cards, popovers, sheets.
    ElevatedBackground,
    /// Separator lines and hairline borders.
    Separator,
    /// Overlay fill for a hovered control.
    FillHover,
    /// Overlay fill for a pressed control.
    FillPressed,
    /// Fill for a disabled control.
    FillDisabled,
    /// The keyboard focus ring.
    FocusRing,
    /// Destructive actions and errors.
    Danger,
    /// Warnings.
    Warning,
    /// Success and confirmation.
    Success,
    /// Link text.
    Link,
    /// The background of selected content: a selected list row, a selected
    /// sidebar item.
    SelectedBackground,
    /// Text and glyphs on [`ColorToken::SelectedBackground`].
    SelectedLabel,
    /// The background of a grouped form section or a card on the window
    /// background.
    GroupBackground,
    /// A sidebar's background.
    SidebarBackground,
    /// Placeholder text in an empty field.
    Placeholder,
    /// The dimming layer behind a modal dialog or sheet.
    Scrim,
    /// Information: neutral notices and banners.
    Info,
    /// The subtle background of a danger banner or error field.
    DangerBackground,
    /// The subtle background of a warning banner.
    WarningBackground,
    /// The subtle background of a success banner.
    SuccessBackground,
    /// The subtle background of an information banner.
    InfoBackground,
    /// The regular stroke around a control (a field, a bordered button).
    /// [`ColorToken::Separator`] is the hairline stroke.
    Border,
    /// The strong stroke: an unchecked checkbox, a radio ring, a slider
    /// track's edge: anything that must stand out at 3:1.
    StrongBorder,
    /// The accent as text or a glyph on the window, control and group
    /// backgrounds: accent-coloured labels, borderless and link-style
    /// buttons, a selected tab's title. Readable at 4.5:1, where
    /// [`ColorToken::Accent`] is a fill tuned for 3:1 against the window.
    AccentText,
    /// The hairline around a group, card or boxed list. May be fully
    /// transparent (the group is then edged by its shadow or fill alone).
    GroupBorder,
}

impl ColorToken {
    /// Every token, in declaration order.
    pub const ALL: [ColorToken; 32] = [
        ColorToken::Label,
        ColorToken::SecondaryLabel,
        ColorToken::TertiaryLabel,
        ColorToken::Accent,
        ColorToken::OnAccent,
        ColorToken::WindowBackground,
        ColorToken::ControlBackground,
        ColorToken::ElevatedBackground,
        ColorToken::Separator,
        ColorToken::FillHover,
        ColorToken::FillPressed,
        ColorToken::FillDisabled,
        ColorToken::FocusRing,
        ColorToken::Danger,
        ColorToken::Warning,
        ColorToken::Success,
        ColorToken::Link,
        ColorToken::SelectedBackground,
        ColorToken::SelectedLabel,
        ColorToken::GroupBackground,
        ColorToken::SidebarBackground,
        ColorToken::Placeholder,
        ColorToken::Scrim,
        ColorToken::Info,
        ColorToken::DangerBackground,
        ColorToken::WarningBackground,
        ColorToken::SuccessBackground,
        ColorToken::InfoBackground,
        ColorToken::Border,
        ColorToken::StrongBorder,
        ColorToken::AccentText,
        ColorToken::GroupBorder,
    ];
}

/// A colour as user code supplies it. Builder methods that take a colour
/// accept `impl Into<Color>`, so an [`Rgba`], a [`SystemColor`] or a
/// [`ColorToken`] can be passed directly.
///
/// * `Rgba` and `System` reach the backend as they are. A system colour is
///   resolved by the platform, so it follows light/dark, accent and
///   contrast changes natively.
/// * `Token` and `Adaptive` are resolved by the core to a protocol colour,
///   reactively: they re-resolve when the theme or the window's appearance
///   changes, patching the widget with `SetProp`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum Color {
    /// A fixed sRGB colour.
    Rgba(Rgba),
    /// A semantic role, resolved through the current theme.
    Token(ColorToken),
    /// A platform colour, resolved by the backend.
    System(SystemColor),
    /// One colour in a light appearance and another in a dark one.
    Adaptive {
        /// Used in light (and any non-dark) appearance.
        light: Rgba,
        /// Used in dark appearance.
        dark: Rgba,
    },
}

impl Color {
    /// A colour that follows the window's light/dark appearance.
    pub const fn adaptive(light: Rgba, dark: Rgba) -> Self {
        Color::Adaptive { light, dark }
    }

    /// The protocol value when no theme or appearance is needed to know it
    /// (`Rgba` and `System`), else `None`.
    pub const fn as_static(self) -> Option<ColorValue> {
        match self {
            Color::Rgba(rgba) => Some(ColorValue::Rgba(rgba)),
            Color::System(system) => Some(ColorValue::System(system)),
            Color::Token(_) | Color::Adaptive { .. } => None,
        }
    }

    /// Resolve against `theme` in `appearance`. Tokens are looked up in the
    /// theme's [`Palette`]; a palette entry may itself be a token (an
    /// alias). Up to [`MAX_TOKEN_ALIASES`] aliases are followed; a longer
    /// chain, which includes any cycle, resolves to the requested token's
    /// [`Theme::macos`] colour.
    ///
    /// The theme's [`Theme::contrast`] applies: under
    /// [`Contrast::High`](super::Contrast::High) a token's entry in
    /// [`Theme::high_contrast`] replaces its palette entry, except in the
    /// Windows preset, whose overrides are a Windows contrast theme's
    /// system colours: there they apply only while the platform reports a
    /// contrast theme, so `resolve` (no contrast theme) gives the standard
    /// colours (see [`Color::resolve_with`]). Under
    /// [`Contrast::System`](super::Contrast::System) this resolves at
    /// standard contrast; the reactive path
    /// ([`ThemeHandle::resolve`](super::ThemeHandle::resolve)) follows the
    /// platform's setting instead.
    pub fn resolve(self, theme: &Theme, appearance: Appearance) -> ColorValue {
        self.resolve_with(theme, appearance, false)
    }

    /// Like [`Color::resolve`], with `increase_contrast` standing for the
    /// platform's setting when the theme's contrast is
    /// [`Contrast::System`](super::Contrast::System).
    ///
    /// [`Contrast::High`](super::Contrast::High) applies the high-contrast
    /// colours whatever `increase_contrast` is, except in the Windows preset
    /// ([`Theme::fluent`]): its high-contrast colours are a Windows contrast
    /// theme's system colours, which without a contrast theme are the
    /// user's ordinary colours (the selection would become the solid accent
    /// shade, 4.53:1 where the standard selection gives 14.48:1). There
    /// `High` follows `increase_contrast`, as `System` does, so an app that
    /// asks for more contrast never gets less.
    /// [`Contrast::Standard`](super::Contrast::Standard) is always standard.
    pub fn resolve_with(
        self,
        theme: &Theme,
        appearance: Appearance,
        increase_contrast: bool,
    ) -> ColorValue {
        self.resolve_at(theme, appearance, theme.resolves_high(increase_contrast))
    }

    /// Resolve with the contrast already decided.
    pub(crate) fn resolve_at(
        self,
        theme: &Theme,
        appearance: Appearance,
        high: bool,
    ) -> ColorValue {
        self.terminal(theme, high).resolve_leaf(appearance)
    }

    /// Whether resolving this colour reads the window's appearance, given
    /// the theme and contrast. Used to subscribe to appearance changes only
    /// when they can change the result.
    pub(crate) fn reads_appearance(self, theme: &Theme, high: bool) -> bool {
        matches!(self.terminal(theme, high), Color::Adaptive { .. })
    }

    /// Whether resolving this colour can depend on the platform's contrast
    /// setting under `theme`: the theme follows the system and some token on
    /// the alias chain has a high-contrast entry.
    pub(crate) fn reads_contrast(self, theme: &Theme) -> bool {
        theme.resolves_high(false) != theme.resolves_high(true)
            && !theme.high_contrast.is_empty()
            && self.terminal(theme, false) != self.terminal(theme, true)
    }

    /// The non-token colour this colour stands for in `theme`, following
    /// palette aliases (see [`Color::resolve`]); `high` reads the
    /// high-contrast overrides first.
    pub(crate) fn terminal(self, theme: &Theme, high: bool) -> Color {
        let Color::Token(requested) = self else {
            return self;
        };
        let entry = |token| {
            high.then(|| theme.high_contrast.get(token))
                .flatten()
                .unwrap_or_else(|| theme.colors.get(token))
        };
        let mut color = entry(requested);
        let mut aliases = 0;
        while let Color::Token(token) = color {
            if aliases == MAX_TOKEN_ALIASES {
                return super::presets::macos_palette().get(requested);
            }
            aliases += 1;
            color = entry(token);
        }
        color
    }

    /// Resolve a colour that is not a token.
    fn resolve_leaf(self, appearance: Appearance) -> ColorValue {
        match self {
            Color::Rgba(rgba) => ColorValue::Rgba(rgba),
            Color::System(system) => ColorValue::System(system),
            Color::Adaptive { light, dark } => ColorValue::Rgba(match appearance {
                Appearance::Dark => dark,
                _ => light,
            }),
            Color::Token(_) => unreachable!("tokens are resolved through the palette"),
        }
    }
}

/// How many token-to-token aliases [`Color::resolve`] follows before giving
/// up and using the system colour for the token.
pub const MAX_TOKEN_ALIASES: usize = 8;

impl From<Rgba> for Color {
    fn from(rgba: Rgba) -> Self {
        Color::Rgba(rgba)
    }
}

impl From<SystemColor> for Color {
    fn from(system: SystemColor) -> Self {
        Color::System(system)
    }
}

impl From<ColorToken> for Color {
    fn from(token: ColorToken) -> Self {
        Color::Token(token)
    }
}

impl From<ColorValue> for Color {
    fn from(value: ColorValue) -> Self {
        match value {
            ColorValue::System(system) => Color::System(system),
            ColorValue::Rgba(rgba) => Color::Rgba(rgba),
        }
    }
}

/// `token`'s field of a palette, borrowed with `$($r)*` (`&` or `&mut`).
macro_rules! palette_slots {
    ($p:ident, $token:ident, $($r:tt)*) => {
        match $token {
            ColorToken::Label => $($r)* $p.label,
            ColorToken::SecondaryLabel => $($r)* $p.secondary_label,
            ColorToken::TertiaryLabel => $($r)* $p.tertiary_label,
            ColorToken::Accent => $($r)* $p.accent,
            ColorToken::OnAccent => $($r)* $p.on_accent,
            ColorToken::WindowBackground => $($r)* $p.window_background,
            ColorToken::ControlBackground => $($r)* $p.control_background,
            ColorToken::ElevatedBackground => $($r)* $p.elevated_background,
            ColorToken::Separator => $($r)* $p.separator,
            ColorToken::FillHover => $($r)* $p.fill_hover,
            ColorToken::FillPressed => $($r)* $p.fill_pressed,
            ColorToken::FillDisabled => $($r)* $p.fill_disabled,
            ColorToken::FocusRing => $($r)* $p.focus_ring,
            ColorToken::Danger => $($r)* $p.danger,
            ColorToken::Warning => $($r)* $p.warning,
            ColorToken::Success => $($r)* $p.success,
            ColorToken::Link => $($r)* $p.link,
            ColorToken::SelectedBackground => $($r)* $p.selected_background,
            ColorToken::SelectedLabel => $($r)* $p.selected_label,
            ColorToken::GroupBackground => $($r)* $p.group_background,
            ColorToken::SidebarBackground => $($r)* $p.sidebar_background,
            ColorToken::Placeholder => $($r)* $p.placeholder,
            ColorToken::Scrim => $($r)* $p.scrim,
            ColorToken::Info => $($r)* $p.info,
            ColorToken::DangerBackground => $($r)* $p.danger_background,
            ColorToken::WarningBackground => $($r)* $p.warning_background,
            ColorToken::SuccessBackground => $($r)* $p.success_background,
            ColorToken::InfoBackground => $($r)* $p.info_background,
            ColorToken::Border => $($r)* $p.border,
            ColorToken::StrongBorder => $($r)* $p.strong_border,
            ColorToken::AccentText => $($r)* $p.accent_text,
            ColorToken::GroupBorder => $($r)* $p.group_border,
        }
    };
}

/// The theme's colour for every [`ColorToken`]. An entry may be any
/// [`Color`], including another token (an alias resolved through the same
/// palette).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub struct Palette {
    pub label: Color,
    pub secondary_label: Color,
    pub tertiary_label: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub window_background: Color,
    pub control_background: Color,
    pub elevated_background: Color,
    pub separator: Color,
    pub fill_hover: Color,
    pub fill_pressed: Color,
    pub fill_disabled: Color,
    pub focus_ring: Color,
    pub danger: Color,
    pub warning: Color,
    pub success: Color,
    pub link: Color,
    pub selected_background: Color,
    pub selected_label: Color,
    pub group_background: Color,
    pub sidebar_background: Color,
    pub placeholder: Color,
    pub scrim: Color,
    pub info: Color,
    pub danger_background: Color,
    pub warning_background: Color,
    pub success_background: Color,
    pub info_background: Color,
    pub border: Color,
    pub strong_border: Color,
    /// [`ColorToken::AccentText`].
    pub accent_text: Color,
    /// [`ColorToken::GroupBorder`].
    pub group_border: Color,
}

impl Palette {
    /// The palette entry for `token`.
    pub fn get(&self, token: ColorToken) -> Color {
        *self.slot(token)
    }

    /// Replace the palette entry for `token`.
    pub fn set(&mut self, token: ColorToken, color: impl Into<Color>) {
        *self.slot_mut(token) = color.into();
    }

    /// Builder form of [`Palette::set`].
    pub fn with(mut self, token: ColorToken, color: impl Into<Color>) -> Self {
        self.set(token, color);
        self
    }

    fn slot(&self, token: ColorToken) -> &Color {
        palette_slots!(self, token, &)
    }

    fn slot_mut(&mut self, token: ColorToken) -> &mut Color {
        palette_slots!(self, token, &mut)
    }
}

/// Colours that replace palette entries at high contrast (see
/// [`Theme::high_contrast`](super::Theme::high_contrast)). Sparse: a token
/// with no entry keeps its palette colour, so an app that edits
/// [`Theme::colors`](super::Theme::colors) changes both contrasts unless
/// the theme overrides that token here.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PaletteOverrides {
    entries: Vec<(ColorToken, Color)>,
}

impl PaletteOverrides {
    /// No overrides.
    pub const fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    /// The override for `token`, if any.
    pub fn get(&self, token: ColorToken) -> Option<Color> {
        self.entries
            .iter()
            .find_map(|&(t, color)| (t == token).then_some(color))
    }

    /// Override `token`.
    pub fn set(&mut self, token: ColorToken, color: impl Into<Color>) {
        let color = color.into();
        match self.entries.iter_mut().find(|(t, _)| *t == token) {
            Some(entry) => entry.1 = color,
            None => self.entries.push((token, color)),
        }
    }

    /// Builder form of [`PaletteOverrides::set`].
    pub fn with(mut self, token: ColorToken, color: impl Into<Color>) -> Self {
        self.set(token, color);
        self
    }

    /// Remove the override for `token`, so it uses its palette colour.
    pub fn remove(&mut self, token: ColorToken) {
        self.entries.retain(|(t, _)| *t != token);
    }

    /// Whether there are no overrides.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Every override, in the order they were first set.
    pub fn iter(&self) -> impl Iterator<Item = (ColorToken, Color)> + '_ {
        self.entries.iter().copied()
    }
}
