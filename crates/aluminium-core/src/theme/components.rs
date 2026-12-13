//! Component styles for the themed tier: per-control, per-state tables
//! written against the theme's tokens.
//!
//! [`Components::standard`] is the one table every built-in theme uses.
//! It refers to colour and metric tokens, never copied values, so a theme
//! (or a design kit) only has to produce tokens: editing a palette or a
//! metric restyles every control and container that refers to it.
//!
//! The themed controls in [`crate::controls`] read these tables; the
//! container styles (`group`, `list_row`, `toolbar`, ...) are for the
//! composed pieces of the semantic components.

use super::color::{Color, ColorToken};
use super::tokens::{Insets, Length, MetricToken, Shadow};
use super::Theme;
use crate::protocol::Rgba;

/// The interaction state a themed control is drawn in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[non_exhaustive]
pub enum ControlState {
    Rest,
    Hover,
    Pressed,
    Focused,
    Disabled,
    Selected,
}

/// How a themed control looks in one state. `None` fields inherit from the
/// rest state (see [`ComponentStyle::resolve`]). Colours and lengths may be
/// tokens; resolve them against the theme where the style is used
/// ([`Theme::resolve`](super::Theme::resolve), [`Length::resolve`],
/// [`Insets::resolve`]), so later edits to the theme carry through.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct StateStyle {
    pub background: Option<Color>,
    pub foreground: Option<Color>,
    pub border: Option<Color>,
    pub border_width: Option<Length>,
    pub radius: Option<Length>,
    pub padding: Option<Insets>,
    pub shadow: Option<Shadow>,
    /// The part's width, for fixed-size parts (a checkbox's box, a
    /// switch's track or thumb). Content-sized parts leave it unset.
    pub width: Option<Length>,
    /// The part's height (see [`StateStyle::width`]).
    pub height: Option<Length>,
}

impl StateStyle {
    /// Fields of `self`, falling back to `base` where `self` has none.
    pub fn or(self, base: StateStyle) -> StateStyle {
        StateStyle {
            background: self.background.or(base.background),
            foreground: self.foreground.or(base.foreground),
            border: self.border.or(base.border),
            border_width: self.border_width.or(base.border_width),
            radius: self.radius.or(base.radius),
            padding: self.padding.or(base.padding),
            shadow: self.shadow.or(base.shadow),
            width: self.width.or(base.width),
            height: self.height.or(base.height),
        }
    }

    pub fn background(mut self, color: impl Into<Color>) -> Self {
        self.background = Some(color.into());
        self
    }
    pub fn foreground(mut self, color: impl Into<Color>) -> Self {
        self.foreground = Some(color.into());
        self
    }
    /// Border colour and width: points or a [`MetricToken`](super::MetricToken).
    pub fn border(mut self, color: impl Into<Color>, width: impl Into<Length>) -> Self {
        self.border = Some(color.into());
        self.border_width = Some(width.into());
        self
    }
    /// Corner radius: points or a [`MetricToken`](super::MetricToken).
    pub fn radius(mut self, radius: impl Into<Length>) -> Self {
        self.radius = Some(radius.into());
        self
    }
    /// Padding: points, a [`MetricToken`](super::MetricToken), `(horizontal, vertical)` of
    /// either, or [`Edges`](crate::style::Edges).
    pub fn padding(mut self, padding: impl Into<Insets>) -> Self {
        self.padding = Some(padding.into());
        self
    }
    pub fn shadow(mut self, shadow: Shadow) -> Self {
        self.shadow = Some(shadow);
        self
    }
    /// A fixed height only (a track or rule whose length follows layout).
    pub fn height(mut self, height: impl Into<Length>) -> Self {
        self.height = Some(height.into());
        self
    }
    /// A fixed size: points or [`MetricToken`](super::MetricToken)s.
    pub fn size(mut self, width: impl Into<Length>, height: impl Into<Length>) -> Self {
        self.width = Some(width.into());
        self.height = Some(height.into());
        self
    }
}

/// A themed control's style in every state.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct ComponentStyle {
    pub rest: StateStyle,
    pub hover: StateStyle,
    pub pressed: StateStyle,
    pub focused: StateStyle,
    pub disabled: StateStyle,
    pub selected: StateStyle,
}

impl ComponentStyle {
    /// A style with only a rest state.
    pub fn new(rest: StateStyle) -> Self {
        Self {
            rest,
            ..Self::default()
        }
    }

    /// The effective style in `state`: that state's fields over the rest
    /// state's.
    pub fn resolve(&self, state: ControlState) -> StateStyle {
        let overlay = match state {
            ControlState::Hover => self.hover,
            ControlState::Pressed => self.pressed,
            ControlState::Focused => self.focused,
            ControlState::Disabled => self.disabled,
            ControlState::Selected => self.selected,
            _ => return self.rest,
        };
        overlay.or(self.rest)
    }
}

/// Button styles, one per visual variant.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct ButtonStyles {
    pub bordered: ComponentStyle,
    pub prominent: ComponentStyle,
    pub plain: ComponentStyle,
    pub link: ComponentStyle,
}

/// Per-control style tables for the themed tier, and the container styles
/// composed pieces use.
///
/// Each control reads the parts it draws: `rest.background` is a surface's
/// fill, `rest.foreground` its text or glyph colour, `rest.border` and
/// `rest.border_width` its stroke, `rest.radius` its corners, `padding` the
/// space around its content, and `width` and `height` a fixed-size part.
/// The `selected` state is "on": a checked checkbox, an on switch, the
/// selected segment.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct Components {
    pub button: ButtonStyles,
    /// A checkbox's box; `foreground` is the check mark.
    pub checkbox: ComponentStyle,
    /// A switch's track; `foreground` is the thumb on an on switch.
    pub switch: ComponentStyle,
    /// A switch's thumb.
    pub switch_thumb: ComponentStyle,
    /// A radio button's circle; `foreground` is the dot.
    pub radio: ComponentStyle,
    /// A slider's track: `background` is the rail, `foreground` the filled
    /// part.
    pub slider: ComponentStyle,
    /// A slider's thumb.
    pub slider_thumb: ComponentStyle,
    /// A progress bar: `background` is the rail, `foreground` the bar.
    pub progress: ComponentStyle,
    /// The closed face of a select; `foreground` is its text and chevron.
    pub select: ComponentStyle,
    /// The chrome around a native text editor (text, secure and number
    /// inputs).
    pub text_field: ComponentStyle,
    /// A separator line: `background` is its colour, `height` its
    /// thickness.
    pub divider: ComponentStyle,
    /// A titled group of rows (a settings section, a grouped form).
    pub group: ComponentStyle,
    /// A list's container (the scrolling area its rows sit in).
    pub list: ComponentStyle,
    /// A row of a list or grouped form; `selected` is a selected row.
    pub list_row: ComponentStyle,
    /// A row of a sidebar's source list.
    pub sidebar_row: ComponentStyle,
    /// A toolbar drawn by the core (where the platform has none).
    pub toolbar: ComponentStyle,
    /// An item in a drawn toolbar.
    pub toolbar_item: ComponentStyle,
    /// A tab in a drawn tab bar; `selected` is the current tab.
    pub tab: ComponentStyle,
    /// The track of a segmented control.
    pub segmented: ComponentStyle,
    /// One segment of a segmented control; `selected` is the chosen one.
    pub segment: ComponentStyle,
    /// The chrome of a search field (around its native editor).
    pub search_field: ComponentStyle,
    /// An in-content banner (information, warning).
    pub banner: ComponentStyle,
    /// A transient toast.
    pub toast: ComponentStyle,
    /// A small count or status badge.
    pub badge: ComponentStyle,
    /// An in-window dialog's panel.
    pub dialog: ComponentStyle,
}

impl Components {
    /// The standard component table, written against colour and metric
    /// tokens only, so every theme and design kit restyles it through its
    /// tokens. Used by every built-in theme.
    pub fn standard() -> Components {
        use ColorToken as T;
        use MetricToken as M;
        let radius = M::RadiusMedium;
        let border = M::BorderWidth;
        let padding = (M::SpacingMd, M::SpacingXs);
        // The indicator of a checkbox or radio button, and a switch's
        // thumb, are as tall as small-control text: the small control
        // height less a quarter of its chrome. Expressed as a factor of
        // `ControlHeightSmall` so it follows the theme (16 of 19 under
        // `Theme::system`, as AppKit draws them).
        let indicator = M::ControlHeightSmall.times(INDICATOR);
        let disabled = StateStyle::default()
            .background(T::FillDisabled)
            .foreground(T::TertiaryLabel);
        let field = ComponentStyle {
            rest: StateStyle::default()
                .background(T::ControlBackground)
                .foreground(T::Label)
                .border(T::Separator, border)
                .radius(radius)
                .padding((M::SpacingSm, M::SpacingXs)),
            hover: StateStyle::default().border(T::SecondaryLabel, border),
            focused: StateStyle::default().border(T::Accent, border),
            disabled,
            ..ComponentStyle::default()
        };
        let toggle = ComponentStyle {
            rest: StateStyle::default()
                .background(T::ControlBackground)
                .foreground(T::OnAccent)
                .border(T::Separator, border)
                .radius(M::RadiusSmall)
                .size(indicator, indicator),
            hover: StateStyle::default().background(T::FillHover),
            pressed: StateStyle::default().background(T::FillPressed),
            selected: StateStyle::default()
                .background(T::Accent)
                .border(T::Accent, border),
            disabled,
            ..ComponentStyle::default()
        };
        let pill = M::ControlHeightSmall.times(0.5);
        let row = ComponentStyle {
            rest: StateStyle::default()
                .foreground(T::Label)
                .radius(M::RadiusSmall)
                .padding(Insets::ROW),
            hover: StateStyle::default().background(T::FillHover),
            pressed: StateStyle::default().background(T::FillPressed),
            selected: StateStyle::default()
                .background(T::Accent)
                .foreground(T::OnAccent),
            disabled: StateStyle::default().foreground(T::TertiaryLabel),
            ..ComponentStyle::default()
        };
        let raised = Shadow::new(SHADOW_RAISED, 0.0, 1.0, 2.0);
        let overlay = Shadow::new(SHADOW_OVERLAY, 0.0, 8.0, 24.0);
        Components {
            button: ButtonStyles {
                bordered: ComponentStyle {
                    rest: StateStyle::default()
                        .background(T::ControlBackground)
                        .foreground(T::Label)
                        .border(T::Separator, border)
                        .radius(radius)
                        .padding(padding)
                        .shadow(Shadow::new(SHADOW_HAIRLINE, 0.0, 1.0, 1.0)),
                    hover: StateStyle::default().background(T::FillHover),
                    pressed: StateStyle::default().background(T::FillPressed),
                    disabled,
                    ..ComponentStyle::default()
                },
                prominent: ComponentStyle {
                    rest: StateStyle::default()
                        .background(T::Accent)
                        .foreground(T::OnAccent)
                        .radius(radius)
                        .padding(padding),
                    disabled,
                    ..ComponentStyle::default()
                },
                plain: ComponentStyle {
                    rest: StateStyle::default()
                        .foreground(T::Label)
                        .radius(radius)
                        .padding(padding),
                    hover: StateStyle::default().background(T::FillHover),
                    pressed: StateStyle::default().background(T::FillPressed),
                    disabled: StateStyle::default().foreground(T::TertiaryLabel),
                    ..ComponentStyle::default()
                },
                link: ComponentStyle {
                    // Text, so the accent's text variant (WS-9 Phase D): the
                    // Accent fill only reaches 3:1 against the window.
                    rest: StateStyle::default().foreground(T::AccentText),
                    pressed: StateStyle::default().foreground(T::SecondaryLabel),
                    disabled: StateStyle::default().foreground(T::TertiaryLabel),
                    ..ComponentStyle::default()
                },
            },
            checkbox: toggle,
            switch: ComponentStyle {
                rest: toggle.rest.background(T::FillPressed).radius(pill).size(
                    M::ControlHeightSmall.times(SWITCH_ASPECT),
                    M::ControlHeightSmall,
                ),
                ..toggle
            },
            switch_thumb: ComponentStyle {
                rest: StateStyle::default()
                    .background(T::ControlBackground)
                    .border(T::Separator, border)
                    .radius(M::ControlHeightSmall.times(INDICATOR / 2.0))
                    .size(indicator, indicator)
                    .shadow(raised),
                disabled: StateStyle::default().background(T::FillDisabled),
                ..ComponentStyle::default()
            },
            radio: ComponentStyle {
                rest: toggle
                    .rest
                    .radius(M::ControlHeightSmall.times(INDICATOR / 2.0)),
                ..toggle
            },
            slider: ComponentStyle {
                rest: StateStyle::default()
                    .background(T::FillPressed)
                    .foreground(T::Accent)
                    .radius(M::RadiusSmall)
                    .height(M::SpacingXs),
                disabled: StateStyle::default().foreground(T::TertiaryLabel),
                ..ComponentStyle::default()
            },
            slider_thumb: ComponentStyle {
                rest: StateStyle::default()
                    .background(T::ControlBackground)
                    .border(T::Separator, border)
                    .radius(M::ControlHeightSmall.times(INDICATOR / 2.0))
                    .size(indicator, indicator)
                    .shadow(raised),
                hover: StateStyle::default().border(T::SecondaryLabel, border),
                pressed: StateStyle::default().background(T::FillPressed),
                focused: StateStyle::default().border(T::FocusRing, M::FocusRingWidth),
                disabled: StateStyle::default().background(T::FillDisabled),
                ..ComponentStyle::default()
            },
            progress: ComponentStyle {
                rest: StateStyle::default()
                    .background(T::FillPressed)
                    .foreground(T::Accent)
                    .radius(M::RadiusSmall)
                    .height(M::SpacingXs),
                ..ComponentStyle::default()
            },
            select: ComponentStyle {
                rest: StateStyle {
                    padding: Some(padding.into()),
                    ..field.rest
                },
                hover: StateStyle::default().background(T::FillHover),
                pressed: StateStyle::default().background(T::FillPressed),
                ..field
            },
            text_field: field,
            divider: ComponentStyle::new(
                StateStyle::default()
                    .background(T::Separator)
                    .height(M::BorderWidth),
            ),
            group: ComponentStyle::new(
                StateStyle::default()
                    .background(T::ElevatedBackground)
                    .border(T::Separator, border)
                    .radius(M::RadiusLarge),
            ),
            list: ComponentStyle::new(
                StateStyle::default()
                    .background(T::ControlBackground)
                    .border(T::Separator, border)
                    .radius(M::RadiusMedium),
            ),
            list_row: row,
            sidebar_row: ComponentStyle {
                rest: row.rest.padding((M::SpacingSm, M::SpacingXs)),
                selected: StateStyle::default().background(T::FillPressed),
                ..row
            },
            toolbar: ComponentStyle::new(
                StateStyle::default()
                    .background(T::WindowBackground)
                    .border(T::Separator, border)
                    .padding((M::SpacingSm, M::SpacingXs)),
            ),
            toolbar_item: ComponentStyle {
                rest: StateStyle::default()
                    .foreground(T::Label)
                    .radius(M::RadiusSmall)
                    .padding((M::SpacingSm, M::SpacingXs)),
                hover: StateStyle::default().background(T::FillHover),
                pressed: StateStyle::default().background(T::FillPressed),
                selected: StateStyle::default().background(T::FillPressed),
                disabled: StateStyle::default().foreground(T::TertiaryLabel),
                ..ComponentStyle::default()
            },
            tab: ComponentStyle {
                rest: StateStyle::default()
                    .foreground(T::SecondaryLabel)
                    .radius(M::RadiusSmall)
                    .padding((M::SpacingMd, M::SpacingXs)),
                hover: StateStyle::default().background(T::FillHover),
                selected: StateStyle::default()
                    .foreground(T::Label)
                    .background(T::ControlBackground),
                disabled: StateStyle::default().foreground(T::TertiaryLabel),
                ..ComponentStyle::default()
            },
            segmented: ComponentStyle::new(
                StateStyle::default()
                    .background(T::FillHover)
                    .radius(radius)
                    .padding(M::SpacingXxs),
            ),
            segment: ComponentStyle {
                rest: StateStyle::default()
                    .foreground(T::Label)
                    .radius(M::RadiusSmall)
                    .padding((M::SpacingMd, M::SpacingXxs)),
                hover: StateStyle::default().background(T::FillHover),
                pressed: StateStyle::default().background(T::FillPressed),
                selected: StateStyle::default()
                    .background(T::ControlBackground)
                    .shadow(raised),
                disabled: StateStyle::default().foreground(T::TertiaryLabel),
                ..ComponentStyle::default()
            },
            search_field: ComponentStyle {
                rest: StateStyle {
                    radius: Some(M::ControlHeightRegular.times(0.5)),
                    background: Some(T::FillHover.into()),
                    ..field.rest
                },
                ..field
            },
            banner: ComponentStyle::new(
                StateStyle::default()
                    .background(T::ElevatedBackground)
                    .foreground(T::Label)
                    .border(T::Separator, border)
                    .radius(radius)
                    .padding((M::SpacingMd, M::SpacingSm)),
            ),
            toast: ComponentStyle::new(
                StateStyle::default()
                    .background(T::ElevatedBackground)
                    .foreground(T::Label)
                    .radius(M::RadiusLarge)
                    .padding((M::SpacingLg, M::SpacingSm))
                    .shadow(overlay),
            ),
            badge: ComponentStyle::new(
                StateStyle::default()
                    .background(T::Accent)
                    .foreground(T::OnAccent)
                    .radius(M::ControlHeightSmall.times(0.5))
                    .padding((M::SpacingXs, Length::Points(0.0))),
            ),
            dialog: ComponentStyle::new(
                StateStyle::default()
                    .background(T::ElevatedBackground)
                    .foreground(T::Label)
                    .border(T::Separator, border)
                    .radius(M::RadiusLarge)
                    .padding(M::SpacingXl)
                    .shadow(overlay),
            ),
        }
    }

    /// The style of `variant` among the button styles.
    pub fn button_style(&self, variant: crate::protocol::ButtonStyle) -> &ComponentStyle {
        use crate::protocol::ButtonStyle as B;
        match variant {
            B::Prominent => &self.button.prominent,
            B::Plain => &self.button.plain,
            B::Link => &self.button.link,
            _ => &self.button.bordered,
        }
    }
}

/// A checkbox's box, a radio button's circle and a switch's thumb, as a
/// fraction of [`MetricToken::ControlHeightSmall`]: 16 of AppKit's 19pt
/// small control height.
pub const INDICATOR: f32 = 16.0 / 19.0;

/// A switch's track width as a multiple of its height (AppKit and WinUI
/// both draw about 2:1; 40 × 20 in WinUI 3).
pub const SWITCH_ASPECT: f32 = 2.0;

// Shadow colours. The palette has no shadow token yet (WS-9 Phase C adds
// `Elevation`); these are translucent black at the platform-typical
// strengths, the same in light and dark.
const SHADOW_HAIRLINE: Color = Color::Rgba(Rgba::new(0, 0, 0, 20));
const SHADOW_RAISED: Color = Color::Rgba(Rgba::new(0, 0, 0, 51));
const SHADOW_OVERLAY: Color = Color::Rgba(Rgba::new(0, 0, 0, 56));

impl StateStyle {
    /// The part's size in points under `theme`, for the axes it fixes.
    pub fn resolved_size(&self, theme: &Theme) -> (Option<f32>, Option<f32>) {
        (
            self.width.map(|w| w.resolve(theme)),
            self.height.map(|h| h.resolve(theme)),
        )
    }
}
