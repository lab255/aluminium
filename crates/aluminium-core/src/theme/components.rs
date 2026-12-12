//! Component styles for the themed tier: per-control, per-state tables
//! written against the theme's tokens.

use super::color::Color;
use super::tokens::{Insets, Length, Shadow};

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

/// Per-control style tables for the themed tier.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
#[non_exhaustive]
pub struct Components {
    pub button: ButtonStyles,
    pub checkbox: ComponentStyle,
    pub switch: ComponentStyle,
    pub radio: ComponentStyle,
    pub slider: ComponentStyle,
    pub progress: ComponentStyle,
    pub select: ComponentStyle,
    pub text_field: ComponentStyle,
}
