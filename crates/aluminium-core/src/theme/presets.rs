//! Built-in themes: [`Theme::system`] and [`Theme::aluminium`].

use super::color::{Color, ColorToken, Palette};
use super::components::{ButtonStyles, ComponentStyle, Components, StateStyle};
use super::tokens::{
    ControlStyle, Easing, MetricToken, Motion, Radii, Shadow, Spacing, ThemeMetrics,
};
use super::typography::{FontWeight, TypeScale, TypeStyle};
use super::{Idiom, LayoutMetrics, Theme};
use crate::protocol::{Rgba, SystemColor};
use std::borrow::Cow;
use std::time::Duration;

const WHITE: Rgba = Rgba::rgb(255, 255, 255);

const fn adaptive(light: Rgba, dark: Rgba) -> Color {
    Color::Adaptive { light, dark }
}

/// The system theme's palette. Every token with a [`SystemColor`]
/// counterpart maps to it, so the backend resolves it and it follows the
/// platform's appearance, accent and contrast settings. The protocol has no
/// system colour yet for the rest (fills, status colours, text on accent),
/// so those are adaptive pairs with platform-typical values. Contains no
/// token aliases: [`Color::resolve`] falls back to it.
pub(crate) const fn system_palette() -> Palette {
    Palette {
        label: Color::System(SystemColor::Label),
        secondary_label: Color::System(SystemColor::SecondaryLabel),
        tertiary_label: Color::System(SystemColor::TertiaryLabel),
        accent: Color::System(SystemColor::Accent),
        on_accent: Color::Rgba(WHITE),
        window_background: Color::System(SystemColor::WindowBackground),
        control_background: Color::System(SystemColor::ControlBackground),
        elevated_background: Color::System(SystemColor::ControlBackground),
        separator: Color::System(SystemColor::Separator),
        fill_hover: adaptive(Rgba::new(0, 0, 0, 13), Rgba::new(255, 255, 255, 18)),
        fill_pressed: adaptive(Rgba::new(0, 0, 0, 31), Rgba::new(255, 255, 255, 38)),
        fill_disabled: adaptive(Rgba::new(0, 0, 0, 10), Rgba::new(255, 255, 255, 13)),
        focus_ring: Color::System(SystemColor::Accent),
        danger: adaptive(Rgba::rgb(255, 59, 48), Rgba::rgb(255, 69, 58)),
        warning: adaptive(Rgba::rgb(255, 149, 0), Rgba::rgb(255, 159, 10)),
        success: adaptive(Rgba::rgb(40, 167, 69), Rgba::rgb(48, 209, 88)),
    }
}

/// The Aluminium palette: every token an adaptive light/dark pair, so the
/// look is identical on every platform.
const fn aluminium_palette() -> Palette {
    Palette {
        label: adaptive(Rgba::rgb(28, 28, 32), Rgba::rgb(242, 242, 245)),
        secondary_label: adaptive(Rgba::rgb(92, 94, 102), Rgba::rgb(170, 172, 180)),
        tertiary_label: adaptive(Rgba::rgb(140, 142, 150), Rgba::rgb(112, 114, 122)),
        accent: adaptive(Rgba::rgb(58, 90, 216), Rgba::rgb(110, 140, 255)),
        on_accent: adaptive(WHITE, Rgba::rgb(12, 16, 34)),
        window_background: adaptive(Rgba::rgb(246, 246, 248), Rgba::rgb(24, 24, 28)),
        control_background: adaptive(WHITE, Rgba::rgb(38, 38, 44)),
        elevated_background: adaptive(WHITE, Rgba::rgb(48, 48, 55)),
        separator: adaptive(Rgba::new(0, 0, 0, 24), Rgba::new(255, 255, 255, 28)),
        fill_hover: adaptive(Rgba::new(0, 0, 0, 10), Rgba::new(255, 255, 255, 14)),
        fill_pressed: adaptive(Rgba::new(0, 0, 0, 22), Rgba::new(255, 255, 255, 28)),
        fill_disabled: adaptive(Rgba::new(0, 0, 0, 8), Rgba::new(255, 255, 255, 10)),
        focus_ring: adaptive(Rgba::new(58, 90, 216, 140), Rgba::new(110, 140, 255, 150)),
        danger: adaptive(Rgba::rgb(210, 40, 40), Rgba::rgb(255, 99, 92)),
        warning: adaptive(Rgba::rgb(196, 112, 0), Rgba::rgb(245, 170, 60)),
        success: adaptive(Rgba::rgb(22, 140, 70), Rgba::rgb(70, 200, 110)),
    }
}

/// macOS's type scale at its 13pt body font. Scaled to the platform's body
/// font when resolved.
const fn system_type_scale() -> TypeScale {
    TypeScale {
        large_title: TypeStyle::new(26.0, FontWeight::REGULAR, 32.0),
        title1: TypeStyle::new(22.0, FontWeight::REGULAR, 26.0),
        title2: TypeStyle::new(17.0, FontWeight::REGULAR, 22.0),
        title3: TypeStyle::new(15.0, FontWeight::REGULAR, 20.0),
        headline: TypeStyle::new(13.0, FontWeight::BOLD, 16.0),
        body: TypeStyle::new(13.0, FontWeight::REGULAR, 16.0),
        callout: TypeStyle::new(12.0, FontWeight::REGULAR, 15.0),
        footnote: TypeStyle::new(10.0, FontWeight::REGULAR, 13.0),
        caption: TypeStyle::new(10.0, FontWeight::REGULAR, 13.0),
        relative_to_platform_body: true,
    }
}

/// A fixed cross-platform scale on a 14pt body.
const fn aluminium_type_scale() -> TypeScale {
    TypeScale {
        large_title: TypeStyle::new(30.0, FontWeight::BOLD, 36.0),
        title1: TypeStyle::new(24.0, FontWeight::SEMIBOLD, 30.0),
        title2: TypeStyle::new(20.0, FontWeight::SEMIBOLD, 26.0),
        title3: TypeStyle::new(17.0, FontWeight::SEMIBOLD, 22.0),
        headline: TypeStyle::new(14.0, FontWeight::SEMIBOLD, 20.0),
        body: TypeStyle::new(14.0, FontWeight::REGULAR, 20.0),
        callout: TypeStyle::new(13.0, FontWeight::REGULAR, 18.0),
        footnote: TypeStyle::new(12.0, FontWeight::REGULAR, 16.0),
        caption: TypeStyle::new(11.0, FontWeight::REGULAR, 14.0),
        relative_to_platform_body: false,
    }
}

const SPACING: Spacing = Spacing {
    xxs: 2.0,
    xs: 4.0,
    sm: 8.0,
    md: 12.0,
    lg: 16.0,
    xl: 24.0,
    xxl: 32.0,
};

const fn system_metrics() -> ThemeMetrics {
    ThemeMetrics {
        spacing: SPACING,
        radius: Radii {
            small: 4.0,
            medium: 6.0,
            large: 10.0,
        },
        border_width: 1.0,
        control_height_small: 19.0,
        control_height_regular: 24.0,
        control_height_large: 30.0,
        focus_ring_width: 3.0,
        focus_ring_offset: 0.0,
    }
}

const fn aluminium_metrics() -> ThemeMetrics {
    ThemeMetrics {
        spacing: SPACING,
        radius: Radii {
            small: 6.0,
            medium: 8.0,
            large: 12.0,
        },
        border_width: 1.0,
        control_height_small: 24.0,
        control_height_regular: 30.0,
        control_height_large: 36.0,
        focus_ring_width: 2.0,
        focus_ring_offset: 2.0,
    }
}

const MOTION: Motion = Motion {
    short: Duration::from_millis(100),
    medium: Duration::from_millis(200),
    long: Duration::from_millis(350),
    easing: Easing::CubicBezier(0.2, 0.0, 0.0, 1.0),
};

/// Component styles written against colour and metric tokens, never
/// copied values, so editing a theme's palette or metrics restyles every
/// component.
fn components() -> Components {
    use ColorToken as T;
    use MetricToken as M;
    let radius = M::RadiusMedium;
    let border = M::BorderWidth;
    let padding = (M::SpacingMd, M::SpacingXs);
    let field = ComponentStyle {
        rest: StateStyle::default()
            .background(T::ControlBackground)
            .foreground(T::Label)
            .border(T::Separator, border)
            .radius(radius)
            .padding((M::SpacingSm, M::SpacingXs)),
        focused: StateStyle::default().border(T::Accent, border),
        disabled: StateStyle::default()
            .background(T::FillDisabled)
            .foreground(T::TertiaryLabel),
        ..ComponentStyle::default()
    };
    let toggle = ComponentStyle {
        rest: StateStyle::default()
            .background(T::ControlBackground)
            .foreground(T::OnAccent)
            .border(T::Separator, border)
            .radius(M::RadiusSmall),
        hover: StateStyle::default().background(T::FillHover),
        pressed: StateStyle::default().background(T::FillPressed),
        selected: StateStyle::default().background(T::Accent),
        disabled: StateStyle::default()
            .background(T::FillDisabled)
            .foreground(T::TertiaryLabel),
        ..ComponentStyle::default()
    };
    Components {
        button: ButtonStyles {
            bordered: ComponentStyle {
                rest: StateStyle::default()
                    .background(T::ControlBackground)
                    .foreground(T::Label)
                    .border(T::Separator, border)
                    .radius(radius)
                    .padding(padding)
                    .shadow(Shadow::new(
                        Color::Rgba(Rgba::new(0, 0, 0, 20)),
                        0.0,
                        1.0,
                        1.0,
                    )),
                hover: StateStyle::default().background(T::FillHover),
                pressed: StateStyle::default().background(T::FillPressed),
                disabled: StateStyle::default()
                    .background(T::FillDisabled)
                    .foreground(T::TertiaryLabel),
                ..ComponentStyle::default()
            },
            prominent: ComponentStyle {
                rest: StateStyle::default()
                    .background(T::Accent)
                    .foreground(T::OnAccent)
                    .radius(radius)
                    .padding(padding),
                disabled: StateStyle::default()
                    .background(T::FillDisabled)
                    .foreground(T::TertiaryLabel),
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
                rest: StateStyle::default().foreground(T::Accent),
                disabled: StateStyle::default().foreground(T::TertiaryLabel),
                ..ComponentStyle::default()
            },
        },
        checkbox: toggle,
        switch: ComponentStyle {
            rest: toggle.rest.radius(M::ControlHeightSmall.times(0.5)),
            ..toggle
        },
        radio: ComponentStyle {
            rest: toggle.rest.radius(M::ControlHeightSmall.times(0.5)),
            ..toggle
        },
        slider: ComponentStyle {
            rest: StateStyle::default()
                .background(T::FillPressed)
                .foreground(T::Accent)
                .radius(M::RadiusSmall),
            disabled: StateStyle::default().foreground(T::TertiaryLabel),
            ..ComponentStyle::default()
        },
        progress: ComponentStyle {
            rest: StateStyle::default()
                .background(T::FillPressed)
                .foreground(T::Accent)
                .radius(M::RadiusSmall),
            ..ComponentStyle::default()
        },
        select: ComponentStyle {
            hover: StateStyle::default().background(T::FillHover),
            ..field
        },
        text_field: field,
    }
}

impl Theme {
    /// The platform-adaptive default theme. Every colour token that has a
    /// platform system colour maps to it (resolved by the backend, so it
    /// follows the system's light/dark, accent and contrast settings), the
    /// type scale starts from the platform's body font, and native controls
    /// keep their platform metrics. A themed control beside a native one
    /// therefore matches by default.
    pub fn system() -> Theme {
        Theme {
            name: Cow::Borrowed("System"),
            colors: system_palette(),
            type_scale: system_type_scale(),
            metrics: system_metrics(),
            motion: MOTION,
            components: components(),
            control_style: ControlStyle::Auto,
            // The headless default stays macOS-shaped (DefaultMetrics);
            // WS-9 Phase C selects the preset by `PlatformMetrics::platform`.
            layout: LayoutMetrics::macos(),
            idiom: Idiom::macos(),
        }
    }

    /// Aluminium's own look: identical on every platform, with a light and
    /// a dark value for every colour token (chosen by each window's
    /// appearance) and a fixed type scale.
    pub fn aluminium() -> Theme {
        Theme {
            name: Cow::Borrowed("Aluminium"),
            colors: aluminium_palette(),
            type_scale: aluminium_type_scale(),
            metrics: aluminium_metrics(),
            motion: MOTION,
            components: components(),
            control_style: ControlStyle::Auto,
            // The headless default stays macOS-shaped (DefaultMetrics);
            // WS-9 Phase C selects the preset by `PlatformMetrics::platform`.
            layout: LayoutMetrics::macos(),
            idiom: Idiom::macos(),
        }
    }
}
