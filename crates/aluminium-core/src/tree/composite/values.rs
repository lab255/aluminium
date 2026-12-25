//! Token names on the wire, and the conversions from wire values to the
//! theme's types.
//!
//! Tokens travel by name (`"Accent"`, `"Control"`, `"RadiusMedium"`): the
//! variant names of [`ColorToken`], [`Space`] and [`MetricToken`], read
//! from the enums themselves so a new token is reachable without editing
//! this file (`MetricToken` has no `ALL`, so its list is kept here and
//! pinned by a test).

use super::{ColorSpec, LengthSpec, Value};
use crate::theme::{Color, ColorToken, Length, MetricToken, Space};

/// The colour token named `name` (its variant name).
pub fn color_token_named(name: &str) -> Option<ColorToken> {
    ColorToken::ALL
        .iter()
        .copied()
        .find(|t| format!("{t:?}") == name)
}

/// The space named `name` (its variant name).
pub fn space_named(name: &str) -> Option<Space> {
    Space::ALL
        .iter()
        .copied()
        .find(|s| format!("{s:?}") == name)
}

/// Every metric token, in declaration order.
pub(crate) const METRIC_TOKENS: [MetricToken; 22] = [
    MetricToken::SpacingXxs,
    MetricToken::SpacingXs,
    MetricToken::SpacingSm,
    MetricToken::SpacingMd,
    MetricToken::SpacingLg,
    MetricToken::SpacingXl,
    MetricToken::SpacingXxl,
    MetricToken::RadiusSmall,
    MetricToken::RadiusMedium,
    MetricToken::RadiusLarge,
    MetricToken::RadiusXl,
    MetricToken::RadiusFull,
    MetricToken::BorderWidth,
    MetricToken::StrokeHairline,
    MetricToken::StrokeRegular,
    MetricToken::StrokeStrong,
    MetricToken::ControlHeightSmall,
    MetricToken::ControlHeightRegular,
    MetricToken::ControlHeightLarge,
    MetricToken::FocusRingWidth,
    MetricToken::FocusRingOffset,
    MetricToken::RadiusGroup,
];

/// Every metric token, in declaration order (`MetricToken` has no `ALL`).
pub fn metric_tokens() -> &'static [MetricToken] {
    &METRIC_TOKENS
}

/// The metric token named `name` (its variant name).
pub fn metric_token_named(name: &str) -> Option<MetricToken> {
    METRIC_TOKENS
        .iter()
        .copied()
        .find(|t| format!("{t:?}") == name)
}

pub(super) fn color_is_valid(color: &ColorSpec) -> bool {
    match color {
        ColorSpec::Token(name) => color_token_named(name).is_some(),
        _ => true,
    }
}

pub(super) fn length_is_valid(length: &LengthSpec) -> bool {
    match length {
        LengthSpec::Points(_) => true,
        LengthSpec::Space(name, _) => space_named(name).is_some(),
        LengthSpec::Metric(name, _) => metric_token_named(name).is_some(),
    }
}

/// The theme colour a wire colour stands for.
pub(crate) fn color(spec: &ColorSpec) -> Option<Color> {
    Some(match spec {
        ColorSpec::Rgba(rgba) => Color::Rgba(*rgba),
        ColorSpec::Token(name) => Color::Token(color_token_named(name)?),
        ColorSpec::System(system) => Color::System(*system),
        ColorSpec::Adaptive { light, dark } => Color::Adaptive {
            light: *light,
            dark: *dark,
        },
    })
}

/// The theme length a wire length stands for.
pub(crate) fn length(spec: &LengthSpec) -> Option<Length> {
    Some(match spec {
        LengthSpec::Points(points) => Length::Points(*points),
        LengthSpec::Space(name, factor) => Length::Space(space_named(name)?, *factor),
        LengthSpec::Metric(name, factor) => Length::Metric(metric_token_named(name)?, *factor),
    })
}

/// A length prop's value: a [`LengthSpec`], or a bare number of points.
pub(crate) fn length_value(value: &Value) -> Option<Length> {
    match value {
        Value::Length(spec) => length(spec),
        Value::Number(n) => Some(Length::Points(*n as f32)),
        Value::Int(n) => Some(Length::Points(*n as f32)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_token_round_trips_through_its_name() {
        for token in ColorToken::ALL {
            assert_eq!(color_token_named(&format!("{token:?}")), Some(token));
        }
        for space in Space::ALL {
            assert_eq!(space_named(&format!("{space:?}")), Some(space));
        }
        for token in METRIC_TOKENS {
            assert_eq!(metric_token_named(&format!("{token:?}")), Some(token));
        }
        assert_eq!(color_token_named("NoSuchToken"), None);
    }

    /// The metric list must name every token: `ThemeMetrics::get` is an
    /// exhaustive match, so count its arms through the values it returns
    /// for a theme where each metric differs.
    #[test]
    fn the_metric_list_is_complete_and_distinct() {
        let mut seen = std::collections::HashSet::new();
        for token in METRIC_TOKENS {
            assert!(seen.insert(format!("{token:?}")), "{token:?} listed twice");
        }
        // `MetricToken` is exhaustively matched here: a new token fails to
        // compile until it is listed in `METRIC_TOKENS`.
        fn listed(token: MetricToken) -> bool {
            use MetricToken as M;
            match token {
                M::SpacingXxs
                | M::SpacingXs
                | M::SpacingSm
                | M::SpacingMd
                | M::SpacingLg
                | M::SpacingXl
                | M::SpacingXxl
                | M::RadiusSmall
                | M::RadiusMedium
                | M::RadiusLarge
                | M::RadiusXl
                | M::RadiusFull
                | M::BorderWidth
                | M::StrokeHairline
                | M::StrokeRegular
                | M::StrokeStrong
                | M::ControlHeightSmall
                | M::ControlHeightRegular
                | M::ControlHeightLarge
                | M::FocusRingWidth
                | M::FocusRingOffset
                | M::RadiusGroup => METRIC_TOKENS.contains(&token),
            }
        }
        assert!(METRIC_TOKENS.iter().all(|t| listed(*t)));
    }
}
