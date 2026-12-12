//! Built-in themes: the three platform presets ([`Theme::macos`],
//! [`Theme::fluent`], [`Theme::adwaita`]), [`Theme::system`] which picks
//! one for the running backend, and [`Theme::aluminium`].
//!
//! Each preset is data: a palette (system colours where the backend
//! resolves them, the platform's published values elsewhere), the
//! platform's type ramp, metrics, layout metrics and idiom, and the shared
//! token-written component styles. Values that were recalled from a
//! platform's published design tokens rather than measured on a running
//! system are marked so; the backends' Phase D confirm them.

use super::color::{Color, ColorToken, Palette, PaletteOverrides};
use super::components::{ButtonStyles, ComponentStyle, Components, StateStyle};
use super::kit::DesignKit;
use super::tokens::{
    Contrast, ControlStyle, Easing, ElevationLevel, Elevations, FocusRingStyle, MetricToken,
    Motion, Radii, Shadow, Spacing, Strokes, ThemeMetrics,
};
use super::typography::{FontWeight, TypeScale, TypeStyle};
use super::{Idiom, LayoutMetrics, Platform, Theme};
use crate::protocol::{Rgba, SystemColor};
use std::borrow::Cow;
use std::time::Duration;

const WHITE: Rgba = Rgba::rgb(255, 255, 255);
const FULL: f32 = 999.0;

const fn adaptive(light: Rgba, dark: Rgba) -> Color {
    Color::Adaptive { light, dark }
}

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba::new(r, g, b, a)
}

const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
    Rgba::rgb(r, g, b)
}

const fn sys(color: SystemColor) -> Color {
    Color::System(color)
}

const fn token(token: ColorToken) -> Color {
    Color::Token(token)
}

/// The platform whose design system applies where this is called: the
/// current backend's [`PlatformMetrics::platform`] while building or
/// handling an event, else the platform this binary was compiled for.
///
/// [`PlatformMetrics::platform`]: crate::metrics::PlatformMetrics::platform
pub(crate) fn current_platform() -> Platform {
    super::platform_context()
        .map(|c| c.platform)
        .unwrap_or_else(Platform::current)
}

// ---------------------------------------------------------------------------
// macOS

/// macOS: every token with a [`SystemColor`] maps to it, so the backend
/// resolves it and it follows the system's appearance, accent and
/// contrast. The rest are adaptive pairs with AppKit's values (system red,
/// orange, green and blue; fills and group backgrounds approximated, not
/// measured). Contains no token aliases: [`Color::resolve`] falls back to
/// it.
pub(crate) const fn macos_palette() -> Palette {
    Palette {
        label: sys(SystemColor::Label),
        secondary_label: sys(SystemColor::SecondaryLabel),
        tertiary_label: sys(SystemColor::TertiaryLabel),
        accent: sys(SystemColor::Accent),
        on_accent: Color::Rgba(WHITE),
        window_background: sys(SystemColor::WindowBackground),
        control_background: sys(SystemColor::ControlBackground),
        elevated_background: sys(SystemColor::ControlBackground),
        separator: sys(SystemColor::Separator),
        fill_hover: adaptive(rgba(0, 0, 0, 13), rgba(255, 255, 255, 18)),
        fill_pressed: adaptive(rgba(0, 0, 0, 31), rgba(255, 255, 255, 38)),
        fill_disabled: adaptive(rgba(0, 0, 0, 10), rgba(255, 255, 255, 13)),
        focus_ring: sys(SystemColor::Accent),
        danger: adaptive(rgb(255, 59, 48), rgb(255, 69, 58)),
        warning: adaptive(rgb(255, 149, 0), rgb(255, 159, 10)),
        success: adaptive(rgb(40, 167, 69), rgb(48, 209, 88)),
        link: sys(SystemColor::Link),
        selected_background: sys(SystemColor::SelectedContentBackground),
        selected_label: Color::Rgba(WHITE),
        group_background: adaptive(rgba(0, 0, 0, 10), rgba(255, 255, 255, 13)),
        sidebar_background: adaptive(rgb(226, 226, 226), rgb(42, 42, 42)),
        placeholder: sys(SystemColor::PlaceholderText),
        scrim: adaptive(rgba(0, 0, 0, 51), rgba(0, 0, 0, 102)),
        info: adaptive(rgb(0, 122, 255), rgb(10, 132, 255)),
        danger_background: adaptive(rgba(255, 59, 48, 31), rgba(255, 69, 58, 46)),
        warning_background: adaptive(rgba(255, 149, 0, 31), rgba(255, 159, 10, 46)),
        success_background: adaptive(rgba(40, 167, 69, 31), rgba(48, 209, 88, 46)),
        info_background: adaptive(rgba(0, 122, 255, 26), rgba(10, 132, 255, 46)),
        border: adaptive(rgba(0, 0, 0, 38), rgba(255, 255, 255, 38)),
        strong_border: adaptive(rgba(0, 0, 0, 128), rgba(255, 255, 255, 128)),
    }
}

/// macOS at "Increase contrast": the system colours follow the setting
/// natively; the literal ones take AppKit's accessible variants.
fn macos_high_contrast() -> PaletteOverrides {
    use ColorToken as T;
    PaletteOverrides::new()
        .with(
            T::FillHover,
            adaptive(rgba(0, 0, 0, 26), rgba(255, 255, 255, 31)),
        )
        .with(
            T::FillPressed,
            adaptive(rgba(0, 0, 0, 51), rgba(255, 255, 255, 61)),
        )
        .with(
            T::Border,
            adaptive(rgba(0, 0, 0, 102), rgba(255, 255, 255, 102)),
        )
        .with(
            T::StrongBorder,
            adaptive(rgba(0, 0, 0, 191), rgba(255, 255, 255, 191)),
        )
        .with(T::Danger, adaptive(rgb(215, 0, 21), rgb(255, 105, 97)))
        .with(T::Warning, adaptive(rgb(201, 52, 0), rgb(255, 179, 64)))
        .with(T::Success, adaptive(rgb(36, 138, 61), rgb(48, 219, 91)))
        .with(T::Info, adaptive(rgb(0, 64, 221), rgb(64, 156, 255)))
}

/// macOS's type scale (the `NSFont.TextStyle` ramp) at its 13pt body font.
/// Scaled to the platform's body font when resolved.
const fn macos_type_scale() -> TypeScale {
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

const SPACING: Spacing = Spacing {
    xxs: 2.0,
    xs: 4.0,
    sm: 8.0,
    md: 12.0,
    lg: 16.0,
    xl: 24.0,
    xxl: 32.0,
};

const STROKES: Strokes = Strokes {
    hairline: 1.0,
    regular: 1.0,
    strong: 2.0,
};

const fn macos_metrics() -> ThemeMetrics {
    ThemeMetrics {
        spacing: SPACING,
        radius: Radii {
            small: 4.0,
            medium: 6.0,
            large: 10.0,
            xl: 16.0,
            full: FULL,
        },
        border_width: 1.0,
        stroke: STROKES,
        control_height_small: 19.0,
        control_height_regular: 24.0,
        control_height_large: 30.0,
        focus_ring_width: 3.0,
        focus_ring_offset: 0.0,
        focus_ring_style: FocusRingStyle::Outline,
    }
}

const MACOS_MOTION: Motion = Motion {
    short: Duration::from_millis(100),
    medium: Duration::from_millis(200),
    long: Duration::from_millis(350),
    easing: Easing::CubicBezier(0.2, 0.0, 0.0, 1.0),
};

/// A shadow colour that deepens in dark appearance.
const fn shadow(light: u8, dark: u8, r: u8, g: u8, b: u8, y: f32, blur: f32) -> Option<Shadow> {
    Some(Shadow::new(
        adaptive(rgba(r, g, b, light), rgba(r, g, b, dark)),
        0.0,
        y,
        blur,
    ))
}

const ELEVATED: Option<Color> = Some(token(ColorToken::ElevatedBackground));

/// AppKit's window and menu shadows, approximated.
const fn macos_elevation() -> Elevations {
    Elevations {
        raised: ElevationLevel::new(shadow(26, 64, 0, 0, 0, 1.0, 2.0), ELEVATED),
        overlay: ElevationLevel::new(shadow(51, 102, 0, 0, 0, 6.0, 16.0), ELEVATED),
        dialog: ElevationLevel::new(shadow(77, 128, 0, 0, 0, 16.0, 40.0), ELEVATED),
        drag: ElevationLevel::new(shadow(64, 115, 0, 0, 0, 8.0, 24.0), ELEVATED),
    }
}

// ---------------------------------------------------------------------------
// Windows: Fluent 2 / WinUI 3

/// WinUI 3's light and dark theme resources, by name, for the tokens the
/// protocol has no system colour for; the rest are system colours the
/// Win32 backend resolves (WinUI's text fills, the user's accent, and the
/// contrast theme's colours). Values from the WinUI 3 theme dictionaries,
/// recalled, not measured on a running system.
pub(crate) const fn fluent_palette() -> Palette {
    Palette {
        label: sys(SystemColor::Label),
        secondary_label: sys(SystemColor::SecondaryLabel),
        tertiary_label: sys(SystemColor::TertiaryLabel),
        accent: sys(SystemColor::Accent),
        on_accent: Color::Rgba(WHITE),
        // SolidBackgroundFillColorBase (the Mica fallback).
        window_background: adaptive(rgb(243, 243, 243), rgb(32, 32, 32)),
        // ControlFillColorDefault.
        control_background: adaptive(rgba(255, 255, 255, 179), rgba(255, 255, 255, 15)),
        // AcrylicBackgroundFillColorDefault, opaque.
        elevated_background: adaptive(rgb(252, 252, 252), rgb(44, 44, 44)),
        // DividerStrokeColorDefault.
        separator: adaptive(rgba(0, 0, 0, 15), rgba(255, 255, 255, 21)),
        // SubtleFillColorSecondary / Tertiary, ControlFillColorDisabled.
        fill_hover: adaptive(rgba(0, 0, 0, 9), rgba(255, 255, 255, 15)),
        fill_pressed: adaptive(rgba(0, 0, 0, 6), rgba(255, 255, 255, 10)),
        fill_disabled: adaptive(rgba(249, 249, 249, 77), rgba(255, 255, 255, 11)),
        // FocusStrokeColorOuter.
        focus_ring: adaptive(rgba(0, 0, 0, 228), WHITE),
        // SystemFillColorCritical / Caution / Success.
        danger: adaptive(rgb(196, 43, 28), rgb(255, 153, 164)),
        warning: adaptive(rgb(157, 93, 0), rgb(252, 225, 0)),
        success: adaptive(rgb(15, 123, 15), rgb(108, 203, 95)),
        link: sys(SystemColor::Link),
        // A selected list item: SubtleFillColorSecondary under normal text,
        // with the accent as its indicator.
        selected_background: adaptive(rgba(0, 0, 0, 9), rgba(255, 255, 255, 15)),
        selected_label: token(ColorToken::Label),
        // CardBackgroundFillColorDefault.
        group_background: adaptive(rgba(255, 255, 255, 179), rgba(255, 255, 255, 13)),
        // The navigation pane sits on the window's Mica.
        sidebar_background: token(ColorToken::WindowBackground),
        placeholder: sys(SystemColor::PlaceholderText),
        // SmokeFillColorDefault.
        scrim: adaptive(rgba(0, 0, 0, 77), rgba(0, 0, 0, 77)),
        // SystemFillColorAttention.
        info: adaptive(rgb(0, 95, 183), rgb(96, 205, 255)),
        // SystemFillColor{Critical,Caution,Success,Attention}Background.
        danger_background: adaptive(rgb(253, 231, 233), rgb(68, 39, 38)),
        warning_background: adaptive(rgb(255, 244, 206), rgb(67, 53, 25)),
        success_background: adaptive(rgb(223, 246, 221), rgb(57, 61, 27)),
        info_background: adaptive(rgba(246, 246, 246, 128), rgba(255, 255, 255, 8)),
        // ControlStrokeColorDefault / ControlStrongStrokeColorDefault.
        border: adaptive(rgba(0, 0, 0, 15), rgba(255, 255, 255, 18)),
        strong_border: adaptive(rgba(0, 0, 0, 114), rgba(255, 255, 255, 139)),
    }
}

/// Under a Windows contrast theme every colour comes from the theme (the
/// Win32 backend resolves system colours to it): backgrounds to Window and
/// ButtonFace, text and strokes to WindowText and GrayText, the accent and
/// selection to Highlight, text on them to the window colour (contrast
/// themes pair HighlightText with Window), and status colours to plain
/// text, as WinUI does.
fn fluent_high_contrast() -> PaletteOverrides {
    use ColorToken as T;
    let mut o = PaletteOverrides::new();
    for t in [T::WindowBackground, T::SidebarBackground] {
        o.set(t, sys(SystemColor::WindowBackground));
    }
    for t in [
        T::ControlBackground,
        T::ElevatedBackground,
        T::GroupBackground,
        T::OnAccent,
        T::SelectedLabel,
        T::DangerBackground,
        T::WarningBackground,
        T::SuccessBackground,
        T::InfoBackground,
    ] {
        o.set(t, sys(SystemColor::ControlBackground));
    }
    for t in [T::Separator, T::Border] {
        o.set(t, sys(SystemColor::Separator));
    }
    for t in [
        T::StrongBorder,
        T::FocusRing,
        T::Danger,
        T::Warning,
        T::Success,
        T::Info,
    ] {
        o.set(t, sys(SystemColor::Label));
    }
    o.set(
        T::SelectedBackground,
        sys(SystemColor::SelectedContentBackground),
    );
    o
}

/// The Fluent type ramp (Segoe UI Variable): Caption 12/16, Body 14/20,
/// Body Strong 14/20 semibold, Body Large 18/24, Subtitle 20/28, Title
/// 28/36 and Title Large 40/52, semibold. Callout has no Fluent step and
/// takes Body's. Scaled to the platform body font, so a backend reporting
/// Segoe UI Variable at 14px gets Fluent's sizes exactly.
const fn fluent_type_scale() -> TypeScale {
    TypeScale {
        large_title: TypeStyle::new(40.0, FontWeight::SEMIBOLD, 52.0),
        title1: TypeStyle::new(28.0, FontWeight::SEMIBOLD, 36.0),
        title2: TypeStyle::new(20.0, FontWeight::SEMIBOLD, 28.0),
        title3: TypeStyle::new(18.0, FontWeight::REGULAR, 24.0),
        headline: TypeStyle::new(14.0, FontWeight::SEMIBOLD, 20.0),
        body: TypeStyle::new(14.0, FontWeight::REGULAR, 20.0),
        callout: TypeStyle::new(14.0, FontWeight::REGULAR, 20.0),
        footnote: TypeStyle::new(12.0, FontWeight::REGULAR, 16.0),
        caption: TypeStyle::new(12.0, FontWeight::REGULAR, 16.0),
        relative_to_platform_body: true,
    }
}

/// WinUI's sizes: 4px corners on controls, 8px on overlays (Fluent's
/// 2/4/8/12 radius tokens), 32px controls (24 compact, 40 large), a 2px
/// focus stroke with a 1px inner stroke.
const fn fluent_metrics() -> ThemeMetrics {
    ThemeMetrics {
        spacing: SPACING,
        radius: Radii {
            small: 2.0,
            medium: 4.0,
            large: 8.0,
            xl: 12.0,
            full: FULL,
        },
        border_width: 1.0,
        stroke: STROKES,
        control_height_small: 24.0,
        control_height_regular: 32.0,
        control_height_large: 40.0,
        focus_ring_width: 2.0,
        focus_ring_offset: 1.0,
        focus_ring_style: FocusRingStyle::TwoTone,
    }
}

/// WinUI's ControlFaster/Fast/Normal durations (83, 167, 250 ms) on
/// Fluent's decelerate curve.
const FLUENT_MOTION: Motion = Motion {
    short: Duration::from_millis(83),
    medium: Duration::from_millis(167),
    long: Duration::from_millis(250),
    easing: Easing::CubicBezier(0.0, 0.0, 0.0, 1.0),
};

/// Fluent 2's shadow ramp: shadow2 (cards), shadow16 (flyouts), shadow64
/// (dialogs), shadow28 (dragged items), each with its key-light
/// component only.
const fn fluent_elevation() -> Elevations {
    Elevations {
        raised: ElevationLevel::new(
            shadow(36, 77, 0, 0, 0, 1.0, 2.0),
            Some(token(ColorToken::GroupBackground)),
        ),
        overlay: ElevationLevel::new(shadow(36, 66, 0, 0, 0, 8.0, 16.0), ELEVATED),
        dialog: ElevationLevel::new(shadow(61, 94, 0, 0, 0, 32.0, 64.0), ELEVATED),
        drag: ElevationLevel::new(shadow(61, 94, 0, 0, 0, 14.0, 28.0), ELEVATED),
    }
}

// ---------------------------------------------------------------------------
// GNOME: libadwaita 1.5

/// libadwaita 1.5's named colours (`window_bg_color`, `view_bg_color`,
/// `card_bg_color`, `accent_color`, `destructive_color`, …), light and
/// dark, recalled from its stylesheet, not measured. The accent, the link
/// and the focus ring are system colours: GTK resolves them from the
/// active theme (libadwaita's `accent_bg_color` and `accent_color`, or the
/// desktop's accent where the platform reports one) and re-applies them
/// when the theme or appearance changes (not yet on a portal-only accent
/// change, a WS-6 follow-up); libadwaita 1.5's blue is their reference
/// value. Two
/// deliberate departures, both for WCAG 1.4.11: the focus ring is the
/// accent at full strength (libadwaita draws it at 50%, about 2.2:1 on the
/// window), and the strong border (no libadwaita equivalent) is 45%
/// foreground.
pub(crate) const fn adwaita_palette() -> Palette {
    Palette {
        label: adaptive(rgba(0, 0, 0, 204), WHITE),
        // `.dim-label`: 55% of the foreground.
        secondary_label: adaptive(rgba(0, 0, 0, 112), rgba(255, 255, 255, 140)),
        tertiary_label: adaptive(rgba(0, 0, 0, 77), rgba(255, 255, 255, 89)),
        // The desktop's accent, which GTK resolves from the theme;
        // libadwaita 1.5's default blue (#3584E4) is only the reference the
        // contrast check uses. GTK repaints it when the theme or appearance
        // changes; a portal-only accent change is not repainted yet (WS-6).
        accent: sys(SystemColor::Accent),
        on_accent: Color::Rgba(WHITE),
        window_background: adaptive(rgb(250, 250, 250), rgb(36, 36, 36)),
        control_background: adaptive(WHITE, rgb(30, 30, 30)),
        elevated_background: adaptive(WHITE, rgb(56, 56, 56)),
        separator: adaptive(rgba(0, 0, 0, 31), rgba(255, 255, 255, 38)),
        fill_hover: adaptive(rgba(0, 0, 0, 14), rgba(255, 255, 255, 18)),
        fill_pressed: adaptive(rgba(0, 0, 0, 33), rgba(255, 255, 255, 41)),
        fill_disabled: adaptive(rgba(0, 0, 0, 10), rgba(255, 255, 255, 13)),
        // libadwaita draws the focus ring in the accent colour.
        focus_ring: sys(SystemColor::Accent),
        danger: adaptive(rgb(192, 28, 40), rgb(255, 123, 99)),
        warning: adaptive(rgb(156, 110, 3), rgb(248, 228, 92)),
        success: adaptive(rgb(27, 133, 83), rgb(143, 240, 164)),
        // `accent_color`, the accent as a foreground.
        link: sys(SystemColor::Link),
        // `.navigation-sidebar` and boxed-list selection: 10% foreground.
        selected_background: adaptive(rgba(0, 0, 0, 26), rgba(255, 255, 255, 26)),
        selected_label: token(ColorToken::Label),
        group_background: adaptive(WHITE, rgba(255, 255, 255, 20)),
        sidebar_background: adaptive(rgb(235, 235, 235), rgb(48, 48, 48)),
        placeholder: adaptive(rgba(0, 0, 0, 102), rgba(255, 255, 255, 128)),
        scrim: adaptive(rgba(0, 0, 0, 51), rgba(0, 0, 0, 128)),
        info: adaptive(rgb(28, 113, 216), rgb(120, 174, 237)),
        danger_background: adaptive(rgba(224, 27, 36, 31), rgba(192, 28, 40, 51)),
        warning_background: adaptive(rgba(229, 165, 10, 38), rgba(205, 147, 9, 51)),
        success_background: adaptive(rgba(46, 194, 126, 38), rgba(38, 162, 105, 51)),
        info_background: adaptive(rgba(53, 132, 228, 31), rgba(53, 132, 228, 51)),
        border: adaptive(rgba(0, 0, 0, 36), rgba(255, 255, 255, 38)),
        strong_border: adaptive(rgba(0, 0, 0, 115), rgba(255, 255, 255, 115)),
    }
}

/// libadwaita's high-contrast stylesheet: full-strength text, 50% borders,
/// stronger dim labels and fills.
fn adwaita_high_contrast() -> PaletteOverrides {
    use ColorToken as T;
    PaletteOverrides::new()
        .with(T::Label, adaptive(rgb(0, 0, 0), WHITE))
        .with(
            T::SecondaryLabel,
            adaptive(rgba(0, 0, 0, 184), rgba(255, 255, 255, 204)),
        )
        .with(
            T::TertiaryLabel,
            adaptive(rgba(0, 0, 0, 140), rgba(255, 255, 255, 153)),
        )
        .with(
            T::Placeholder,
            adaptive(rgba(0, 0, 0, 140), rgba(255, 255, 255, 153)),
        )
        .with(
            T::Separator,
            adaptive(rgba(0, 0, 0, 128), rgba(255, 255, 255, 128)),
        )
        .with(
            T::Border,
            adaptive(rgba(0, 0, 0, 128), rgba(255, 255, 255, 128)),
        )
        .with(
            T::StrongBorder,
            adaptive(rgba(0, 0, 0, 204), rgba(255, 255, 255, 204)),
        )
        .with(
            T::FillHover,
            adaptive(rgba(0, 0, 0, 26), rgba(255, 255, 255, 31)),
        )
        .with(
            T::FillPressed,
            adaptive(rgba(0, 0, 0, 51), rgba(255, 255, 255, 61)),
        )
}

/// libadwaita's style classes at its 11pt (Cantarell) body: `.large-title`
/// 26pt light, `.title-1` 20pt and `.title-2` 15pt extra-bold, `.title-3`
/// 15pt bold, `.heading` bold body, `.caption` 9pt. Callout has no class
/// and takes the body's; footnote is `.caption`. Scaled to the platform
/// body font, which GTK reports in pixels.
const fn adwaita_type_scale() -> TypeScale {
    TypeScale {
        large_title: TypeStyle::new(26.0, FontWeight(300), 32.0),
        title1: TypeStyle::new(20.0, FontWeight(800), 26.0),
        title2: TypeStyle::new(15.0, FontWeight(800), 20.0),
        title3: TypeStyle::new(15.0, FontWeight::BOLD, 20.0),
        headline: TypeStyle::new(11.0, FontWeight::BOLD, 15.0),
        body: TypeStyle::new(11.0, FontWeight::REGULAR, 15.0),
        callout: TypeStyle::new(11.0, FontWeight::REGULAR, 15.0),
        footnote: TypeStyle::new(9.0, FontWeight::REGULAR, 12.0),
        caption: TypeStyle::new(9.0, FontWeight::REGULAR, 12.0),
        relative_to_platform_body: true,
    }
}

/// libadwaita's sizes: 6px button and entry radii, 12px cards and
/// popovers, 18px dialogs; 34px controls (24 small, 42 large); a 6/12/18
/// spacing rhythm; a 2px focus ring.
const fn adwaita_metrics() -> ThemeMetrics {
    ThemeMetrics {
        spacing: Spacing {
            xxs: 2.0,
            xs: 4.0,
            sm: 6.0,
            md: 12.0,
            lg: 18.0,
            xl: 24.0,
            xxl: 36.0,
        },
        radius: Radii {
            small: 4.0,
            medium: 6.0,
            large: 12.0,
            xl: 18.0,
            full: FULL,
        },
        border_width: 1.0,
        stroke: STROKES,
        control_height_small: 24.0,
        control_height_regular: 34.0,
        control_height_large: 42.0,
        focus_ring_width: 2.0,
        focus_ring_offset: 0.0,
        focus_ring_style: FocusRingStyle::Outline,
    }
}

/// libadwaita's 200 ms ease-out-cubic transitions.
const ADWAITA_MOTION: Motion = Motion {
    short: Duration::from_millis(100),
    medium: Duration::from_millis(200),
    long: Duration::from_millis(300),
    easing: Easing::CubicBezier(0.215, 0.61, 0.355, 1.0),
};

/// libadwaita's card, popover and dialog shadows (its #000006 shade),
/// key component only.
const fn adwaita_elevation() -> Elevations {
    Elevations {
        raised: ElevationLevel::new(
            shadow(18, 77, 0, 0, 6, 1.0, 3.0),
            Some(token(ColorToken::GroupBackground)),
        ),
        overlay: ElevationLevel::new(shadow(23, 92, 0, 0, 6, 2.0, 14.0), ELEVATED),
        dialog: ElevationLevel::new(shadow(36, 128, 0, 0, 6, 4.0, 24.0), ELEVATED),
        drag: ElevationLevel::new(shadow(36, 115, 0, 0, 6, 4.0, 16.0), ELEVATED),
    }
}

/// Component styles written against colour and metric tokens, never
/// copied values, so editing a theme's palette or metrics restyles every
/// component.
pub(crate) fn components() -> Components {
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
    /// The platform-default design system for the backend in use: the
    /// preset for its [`PlatformMetrics::platform`] ([`Theme::macos`],
    /// [`Theme::fluent`] or [`Theme::adwaita`]), with the layout metrics the
    /// backend reports ([`PlatformMetrics::layout_metrics`]). Called while
    /// building or handling an event, that is the running backend's (the
    /// headless backend reports macOS); inside a computed theme
    /// (`ThemeSource::computed`), the backend of the window it was put in
    /// place for, even when a signal written outside the core re-evaluates
    /// it; called anywhere else, the platform this binary was compiled for,
    /// with its starting layout table.
    ///
    /// It is also the theme of an app that sets none.
    ///
    /// [`PlatformMetrics::platform`]: crate::metrics::PlatformMetrics::platform
    /// [`PlatformMetrics::layout_metrics`]: crate::metrics::PlatformMetrics::layout_metrics
    ///
    /// Its name is "System"; every other field is the preset's.
    pub fn system() -> Theme {
        Theme::system_for(super::platform_context())
    }

    /// [`Theme::system`] for a platform context (`None`: the compile
    /// target's preset).
    pub(crate) fn system_for(context: Option<super::PlatformContext>) -> Theme {
        let theme = match context {
            Some(c) => Theme::for_platform(c.platform).with_layout(c.layout),
            None => Theme::for_platform(Platform::current()),
        };
        theme.with_name("System")
    }

    /// The preset for `platform`.
    pub fn for_platform(platform: Platform) -> Theme {
        match platform {
            Platform::Windows => Theme::fluent(),
            Platform::Linux => Theme::adwaita(),
            _ => Theme::macos(),
        }
    }

    /// macOS's design system: AppKit's system colours (resolved by the
    /// backend, so they follow appearance, accent and "Increase contrast"),
    /// the `NSFont.TextStyle` ramp scaled to the platform's body font,
    /// AppKit's control sizes and the macOS layout metrics and idiom.
    /// Available on every platform, for tests and previews.
    pub fn macos() -> Theme {
        Theme {
            name: Cow::Borrowed("macOS"),
            colors: macos_palette(),
            type_scale: macos_type_scale(),
            metrics: macos_metrics(),
            motion: MACOS_MOTION,
            components: components(),
            control_style: ControlStyle::Auto,
            layout: LayoutMetrics::macos(),
            idiom: Idiom::macos(),
            elevation: macos_elevation(),
            contrast: Contrast::System,
            high_contrast: macos_high_contrast(),
            native_palette: Some(Platform::MacOS),
        }
    }

    /// Windows 11's design system, as close to WinUI 3 as Win32 allows:
    /// WinUI's theme colours (the user's accent and WinUI's text fills
    /// through the backend's system colours; fills, strokes and status
    /// colours from WinUI's theme resources), the Segoe UI Variable type
    /// ramp, 4px corners and 32px controls, WinUI's motion, and the Windows
    /// layout metrics and idiom. Under a contrast theme every colour comes
    /// from the theme. Available on every platform.
    pub fn fluent() -> Theme {
        Theme {
            name: Cow::Borrowed("Fluent"),
            colors: fluent_palette(),
            type_scale: fluent_type_scale(),
            metrics: fluent_metrics(),
            motion: FLUENT_MOTION,
            components: components(),
            control_style: ControlStyle::Auto,
            layout: LayoutMetrics::windows(),
            idiom: Idiom::windows(),
            elevation: fluent_elevation(),
            contrast: Contrast::System,
            high_contrast: fluent_high_contrast(),
            native_palette: Some(Platform::Windows),
        }
    }

    /// GNOME's design system, libadwaita 1.5's palette and metrics: its
    /// named colours, style-class type ramp scaled to the platform's body
    /// font, 6px and 12px radii, 34px controls, and the GNOME layout
    /// metrics and idiom, with its high-contrast stylesheet's colours.
    /// Available on every platform.
    pub fn adwaita() -> Theme {
        Theme {
            name: Cow::Borrowed("Adwaita"),
            colors: adwaita_palette(),
            type_scale: adwaita_type_scale(),
            metrics: adwaita_metrics(),
            motion: ADWAITA_MOTION,
            components: components(),
            control_style: ControlStyle::Auto,
            layout: LayoutMetrics::gnome(),
            idiom: Idiom::gnome(),
            elevation: adwaita_elevation(),
            contrast: Contrast::System,
            high_contrast: adwaita_high_contrast(),
            native_palette: Some(Platform::Linux),
        }
    }

    /// Aluminium's own look, identical on every platform:
    /// [`DesignKit::aluminium`] built. A light and a dark value for every
    /// colour token (chosen by each window's appearance), a fixed type
    /// scale, and the themed control tier. Its idiom is the platform's.
    pub fn aluminium() -> Theme {
        DesignKit::aluminium().build()
    }
}
