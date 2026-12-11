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
}

impl ColorToken {
    /// Every token, in declaration order.
    pub const ALL: [ColorToken; 16] = [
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
    /// alias). A chain of more than [`MAX_TOKEN_ALIASES`] aliases, which
    /// includes any cycle, resolves to the token's [`Theme::system`] colour.
    pub fn resolve(self, theme: &Theme, appearance: Appearance) -> ColorValue {
        let Color::Token(requested) = self else {
            return self.resolve_leaf(appearance);
        };
        let mut color = self;
        for _ in 0..=MAX_TOKEN_ALIASES {
            match color {
                Color::Token(token) => color = theme.colors.get(token),
                other => return other.resolve_leaf(appearance),
            }
        }
        super::presets::system_palette()
            .get(requested)
            .resolve_leaf(appearance)
    }

    /// Whether resolving this colour reads the window's appearance, given
    /// the theme. Used to subscribe to appearance changes only when they can
    /// change the result.
    pub(crate) fn reads_appearance(self, theme: &Theme) -> bool {
        let mut color = self;
        for _ in 0..=MAX_TOKEN_ALIASES {
            match color {
                Color::Token(token) => color = theme.colors.get(token),
                Color::Adaptive { .. } => return true,
                _ => return false,
            }
        }
        // An over-long chain falls back to the system palette, which has
        // adaptive entries.
        true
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
        match token {
            ColorToken::Label => &self.label,
            ColorToken::SecondaryLabel => &self.secondary_label,
            ColorToken::TertiaryLabel => &self.tertiary_label,
            ColorToken::Accent => &self.accent,
            ColorToken::OnAccent => &self.on_accent,
            ColorToken::WindowBackground => &self.window_background,
            ColorToken::ControlBackground => &self.control_background,
            ColorToken::ElevatedBackground => &self.elevated_background,
            ColorToken::Separator => &self.separator,
            ColorToken::FillHover => &self.fill_hover,
            ColorToken::FillPressed => &self.fill_pressed,
            ColorToken::FillDisabled => &self.fill_disabled,
            ColorToken::FocusRing => &self.focus_ring,
            ColorToken::Danger => &self.danger,
            ColorToken::Warning => &self.warning,
            ColorToken::Success => &self.success,
        }
    }

    fn slot_mut(&mut self, token: ColorToken) -> &mut Color {
        match token {
            ColorToken::Label => &mut self.label,
            ColorToken::SecondaryLabel => &mut self.secondary_label,
            ColorToken::TertiaryLabel => &mut self.tertiary_label,
            ColorToken::Accent => &mut self.accent,
            ColorToken::OnAccent => &mut self.on_accent,
            ColorToken::WindowBackground => &mut self.window_background,
            ColorToken::ControlBackground => &mut self.control_background,
            ColorToken::ElevatedBackground => &mut self.elevated_background,
            ColorToken::Separator => &mut self.separator,
            ColorToken::FillHover => &mut self.fill_hover,
            ColorToken::FillPressed => &mut self.fill_pressed,
            ColorToken::FillDisabled => &mut self.fill_disabled,
            ColorToken::FocusRing => &mut self.focus_ring,
            ColorToken::Danger => &mut self.danger,
            ColorToken::Warning => &mut self.warning,
            ColorToken::Success => &mut self.success,
        }
    }
}
