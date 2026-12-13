//! WS-9 Phase D acceptance: the platform defaults.
//!
//! This file is the single place the values of `docs/design/WAVE4B.md`
//! §2.3 (macOS), §2.4 (Windows), §2.5 (Linux) and §2.6 (the kits) are
//! repeated. Every "Becomes" value and every row marked "unchanged" is
//! asserted against the preset, and the §2.6 parameters against the four
//! built-in kits.

use super::kit::{
    Accent, Density, DesignKit, ElevationStyle, FocusRing, MotionStyle, Neutral, RadiusScale,
    TypeRamp,
};
use super::*;
use crate::protocol::{Appearance, ControlSize, FontFamily, Rgba, SystemColor};

const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba::new(r, g, b, a)
}

const fn rgb(r: u8, g: u8, b: u8) -> Rgba {
    Rgba::rgb(r, g, b)
}

fn adaptive(light: Rgba, dark: Rgba) -> Color {
    Color::adaptive(light, dark)
}

/// `(size, weight, line height)` of a role.
fn ty(theme: &Theme, role: TextRole) -> (f32, u16, f32) {
    let s = theme.type_scale.get(role);
    (s.size, s.weight.0, s.line_height)
}

fn heights(theme: &Theme) -> [f32; 3] {
    [ControlSize::Small, ControlSize::Regular, ControlSize::Large]
        .map(|s| theme.metrics.control_height(s))
}

fn row_heights(layout: &LayoutMetrics) -> [f32; 3] {
    [ControlSize::Small, ControlSize::Regular, ControlSize::Large].map(|s| layout.row_height(s))
}

/// `(window_margin, window_margin_block, control, related, group,
/// section_header, button)`.
fn spacing(l: &LayoutMetrics) -> [f32; 7] {
    [
        l.window_margin,
        l.window_margin_block,
        l.control,
        l.related,
        l.group,
        l.section_header,
        l.button,
    ]
}

/// The four radius steps.
fn radii(theme: &Theme) -> [f32; 4] {
    let r = &theme.metrics.radius;
    [r.small, r.medium, r.large, r.xl]
}

fn high(theme: &Theme, token: ColorToken) -> Option<Color> {
    theme.high_contrast.get(token)
}

// ---------------------------------------------------------------------------
// §2.3 macOS

#[test]
fn macos_preset_matches_wave4b_2_3() {
    let t = Theme::macos();
    use TextRole as R;
    // Type: footnote becomes 11/14; the other roles are unchanged.
    assert_eq!(ty(&t, R::Footnote), (11.0, 400, 14.0));
    assert_eq!(ty(&t, R::LargeTitle), (26.0, 400, 32.0));
    assert_eq!(ty(&t, R::Title1), (22.0, 400, 26.0));
    assert_eq!(ty(&t, R::Title2), (17.0, 400, 22.0));
    assert_eq!(ty(&t, R::Title3), (15.0, 400, 20.0));
    assert_eq!(ty(&t, R::Headline), (13.0, 700, 16.0));
    assert_eq!(ty(&t, R::Body), (13.0, 400, 16.0));
    assert_eq!(ty(&t, R::Callout), (12.0, 400, 15.0));
    assert_eq!(ty(&t, R::Caption), (10.0, 400, 13.0));

    let l = &t.layout;
    // window_margin / block 20 / 20; control, related, group,
    // section_header, button 8, 6, 20, 6, 12 unchanged.
    assert_eq!(spacing(l), [20.0, 20.0, 8.0, 6.0, 20.0, 6.0, 12.0]);
    assert_eq!((l.row_inset_horizontal, l.row_inset_vertical), (12.0, 8.0));
    assert_eq!(row_heights(l), [24.0, 28.0, 32.0]);
    assert_eq!(l.form_row_min_height, 36.0);
    assert_eq!(l.sidebar_row_height, 28.0);
    assert_eq!(l.row_gap, 0.0);
    assert_eq!(heights(&t), [19.0, 24.0, 30.0]);
    assert_eq!(t.metrics.radius_group, 10.0);

    let c = &t.colors;
    assert_eq!(
        c.group_background,
        adaptive(rgba(0, 0, 0, 10), rgba(255, 255, 255, 13))
    );
    assert_eq!(
        c.group_border,
        adaptive(rgba(0, 0, 0, 15), rgba(255, 255, 255, 15))
    );
    assert_eq!(c.accent, Color::System(SystemColor::Accent));
    // TODO(WS-1D2): the protocol's text-on-accent colour once on `main`.
    assert_eq!(c.on_accent, Color::Rgba(rgb(255, 255, 255)));
    assert_eq!(c.accent_text, Color::System(SystemColor::Accent));
    // Focus ring: 3pt, offset 0, outline, accent (unchanged).
    assert_eq!(t.metrics.focus_ring_width, 3.0);
    assert_eq!(t.metrics.focus_ring_offset, 0.0);
    assert_eq!(t.metrics.focus_ring_style, FocusRingStyle::Outline);
    assert_eq!(c.focus_ring, Color::System(SystemColor::Accent));
    // High contrast adds GroupBorder 40%.
    assert_eq!(
        high(&t, ColorToken::GroupBorder),
        Some(adaptive(rgba(0, 0, 0, 102), rgba(255, 255, 255, 102)))
    );
    assert_eq!(t.window_background, None);
}

// ---------------------------------------------------------------------------
// §2.4 Windows (Fluent)

#[test]
fn fluent_preset_matches_wave4b_2_4() {
    let t = Theme::fluent();
    use TextRole as R;
    // The WinUI type ramp, unchanged.
    assert_eq!(ty(&t, R::Caption), (12.0, 400, 16.0));
    assert_eq!(ty(&t, R::Body), (14.0, 400, 20.0));
    assert_eq!(ty(&t, R::Headline), (14.0, 600, 20.0));
    assert_eq!(ty(&t, R::Title3), (18.0, 400, 24.0));
    assert_eq!(ty(&t, R::Title2), (20.0, 600, 28.0));
    assert_eq!(ty(&t, R::Title1), (28.0, 600, 36.0));
    assert_eq!(ty(&t, R::LargeTitle), (40.0, 600, 52.0));

    let l = &t.layout;
    // 24 / 24; control 8, related 8, group 30, section_header 6, button 8.
    assert_eq!(spacing(l), [24.0, 24.0, 8.0, 8.0, 30.0, 6.0, 8.0]);
    assert_eq!((l.row_inset_horizontal, l.row_inset_vertical), (16.0, 16.0));
    assert_eq!(l.row_height(ControlSize::Regular), 40.0);
    assert_eq!(l.form_row_min_height, 68.0);
    assert_eq!(l.sidebar_row_height, 36.0);
    assert_eq!(l.row_gap, 4.0);
    assert_eq!(l.content_max_width, Some(1000.0));
    assert_eq!(l.sidebar_width, WidthRange::new(48.0, 320.0, 320.0));
    assert_eq!(heights(&t), [24.0, 32.0, 40.0]);
    assert_eq!(radii(&t), [2.0, 4.0, 8.0, 12.0]);
    assert_eq!(t.metrics.radius_group, 4.0);

    let c = &t.colors;
    assert_eq!(
        c.group_background,
        adaptive(rgba(255, 255, 255, 179), rgba(255, 255, 255, 13))
    );
    assert_eq!(
        c.group_border,
        adaptive(rgba(0, 0, 0, 15), rgba(0, 0, 0, 25))
    );
    assert_eq!(
        c.elevated_background,
        adaptive(rgb(249, 249, 249), rgb(44, 44, 44))
    );
    // Separator, border, strong border: unchanged.
    assert_eq!(
        c.separator,
        adaptive(rgba(0, 0, 0, 15), rgba(255, 255, 255, 21))
    );
    assert_eq!(
        c.border,
        adaptive(rgba(0, 0, 0, 15), rgba(255, 255, 255, 18))
    );
    assert_eq!(
        c.strong_border,
        adaptive(rgba(0, 0, 0, 114), rgba(255, 255, 255, 139))
    );
    assert_eq!(c.accent, Color::System(SystemColor::Accent));
    // TODO(WS-1D2): white until the protocol's text-on-accent colour lands.
    assert_eq!(c.on_accent, Color::Rgba(rgb(255, 255, 255)));
    assert_eq!(c.accent_text, Color::System(SystemColor::Link));
    // Focus ring: 2px outer, offset 1, two-tone (unchanged).
    assert_eq!(t.metrics.focus_ring_width, 2.0);
    assert_eq!(t.metrics.focus_ring_offset, 1.0);
    assert_eq!(t.metrics.focus_ring_style, FocusRingStyle::TwoTone);
    // High contrast adds GroupBorder → Label, AccentText → Link.
    assert_eq!(
        high(&t, ColorToken::GroupBorder),
        Some(Color::System(SystemColor::Label))
    );
    assert_eq!(
        high(&t, ColorToken::AccentText),
        Some(Color::System(SystemColor::Link))
    );
    assert_eq!(t.window_background, None);
}

// ---------------------------------------------------------------------------
// §2.5 Linux (Adwaita)

#[test]
fn adwaita_preset_matches_wave4b_2_5() {
    let t = Theme::adwaita();
    use TextRole as R;
    assert_eq!(ty(&t, R::LargeTitle), (24.0, 300, 30.0));
    // The other roles, unchanged.
    assert_eq!(ty(&t, R::Title1), (20.0, 800, 26.0));
    assert_eq!(ty(&t, R::Title2), (15.0, 800, 20.0));
    assert_eq!(ty(&t, R::Title3), (15.0, 700, 20.0));
    assert_eq!(ty(&t, R::Headline), (11.0, 700, 15.0));
    assert_eq!(ty(&t, R::Body), (11.0, 400, 15.0));
    assert_eq!(ty(&t, R::Caption), (9.0, 400, 12.0));

    let l = &t.layout;
    // 12 / 24; control, related, group, section_header, button 6, 6, 24,
    // 12, 6 unchanged.
    assert_eq!(spacing(l), [12.0, 24.0, 6.0, 6.0, 24.0, 12.0, 6.0]);
    assert_eq!((l.row_inset_horizontal, l.row_inset_vertical), (12.0, 8.0));
    assert_eq!(l.row_height(ControlSize::Regular), 50.0);
    assert_eq!(l.form_row_min_height, 50.0);
    assert_eq!(l.sidebar_row_height, 36.0);
    assert_eq!(l.row_gap, 0.0);
    assert_eq!(l.content_max_width, Some(600.0));
    assert_eq!(l.sidebar_width, WidthRange::new(180.0, 240.0, 280.0));
    assert_eq!(heights(&t), [24.0, 34.0, 42.0]);
    assert_eq!(radii(&t), [4.0, 6.0, 12.0, 18.0]);
    assert_eq!(t.metrics.radius_group, 12.0);

    let c = &t.colors;
    assert_eq!(
        c.group_background,
        adaptive(rgb(255, 255, 255), rgba(255, 255, 255, 20))
    );
    assert_eq!(c.group_border, adaptive(rgba(0, 0, 6, 8), rgba(0, 0, 0, 0)));
    assert_eq!(
        c.separator,
        adaptive(rgba(0, 0, 0, 38), rgba(255, 255, 255, 38))
    );
    assert_eq!(c.accent, Color::System(SystemColor::Accent));
    assert_eq!(c.accent_text, Color::System(SystemColor::Link));
    assert_eq!(c.on_accent, Color::Rgba(rgb(255, 255, 255)));
    // Focus ring: 2px, offset −2, outline, accent at full strength.
    assert_eq!(t.metrics.focus_ring_width, 2.0);
    assert_eq!(t.metrics.focus_ring_offset, -2.0);
    assert_eq!(t.metrics.focus_ring_style, FocusRingStyle::Outline);
    assert_eq!(c.focus_ring, Color::System(SystemColor::Accent));
    assert_eq!(
        high(&t, ColorToken::GroupBorder),
        Some(adaptive(rgba(0, 0, 0, 128), rgba(255, 255, 255, 128)))
    );
    assert_eq!(t.window_background, None);
}

// ---------------------------------------------------------------------------
// §2.6 The kits

/// The §2.6 parameters of one kit.
struct KitRow {
    kit: fn() -> DesignKit,
    name: &'static str,
    accent: Rgba,
    neutral: Neutral,
    radius: RadiusScale,
    density: Density,
    /// Base, ratio, regular weight, emphasis weight.
    type_scale: (f32, f32, u16, u16),
    control_height: f32,
    elevation: ElevationStyle,
    /// Width, contrast.
    stroke: (f32, f32),
    /// Width, offset.
    focus_ring: (f32, f32),
    /// The built group radius.
    radius_group: f32,
}

const KITS: [KitRow; 4] = [
    KitRow {
        kit: DesignKit::aluminium,
        name: "Aluminium",
        accent: rgb(0x3A, 0x5A, 0xD8),
        neutral: Neutral::tinted(250.0, 0.012).with_contrast(0.55),
        radius: RadiusScale::rounded(8.0),
        density: Density::Regular,
        type_scale: (14.0, 1.2, 400, 600),
        control_height: 30.0,
        elevation: ElevationStyle::Shadow,
        stroke: (1.0, 0.5),
        focus_ring: (2.0, 2.0),
        radius_group: 12.0,
    },
    KitRow {
        kit: DesignKit::graphite,
        name: "Graphite",
        accent: rgb(0x1F, 0x9E, 0x8F),
        neutral: Neutral::tinted(250.0, 0.004).with_contrast(0.8),
        radius: RadiusScale::rounded(3.0),
        density: Density::Compact,
        type_scale: (12.0, 1.15, 400, 600),
        control_height: 26.0,
        elevation: ElevationStyle::Flat,
        stroke: (1.0, 0.8),
        focus_ring: (2.0, 0.0),
        radius_group: 4.5,
    },
    KitRow {
        kit: DesignKit::sorbet,
        name: "Sorbet",
        accent: rgb(0xE8, 0x59, 0x0C),
        neutral: Neutral::tinted(55.0, 0.015).with_contrast(0.4),
        radius: RadiusScale::pill(12.0),
        density: Density::Comfortable,
        type_scale: (15.0, 1.25, 400, 700),
        control_height: 34.0,
        elevation: ElevationStyle::Shadow,
        stroke: (1.0, 0.3),
        focus_ring: (3.0, 2.0),
        radius_group: 18.0,
    },
    KitRow {
        kit: DesignKit::paper,
        name: "Paper",
        accent: rgb(0xB3, 0x26, 0x1E),
        neutral: Neutral::tinted(85.0, 0.012).with_contrast(1.0),
        radius: RadiusScale::sharp(),
        density: Density::Regular,
        type_scale: (14.0, 1.333, 400, 700),
        control_height: 30.0,
        elevation: ElevationStyle::Tinted,
        stroke: (1.0, 1.0),
        focus_ring: (2.0, 2.0),
        radius_group: 0.0,
    },
];

#[test]
fn the_four_kits_match_wave4b_2_6() {
    for row in &KITS {
        let kit = (row.kit)();
        let n = row.name;
        assert_eq!(kit.name, n);
        assert_eq!(kit.accent, Accent::Seed(row.accent), "{n}");
        assert_eq!(kit.neutral, row.neutral, "{n}");
        assert_eq!(kit.radius, row.radius, "{n}");
        assert_eq!(kit.density, row.density, "{n}");
        let (base, ratio, regular, emphasis) = row.type_scale;
        assert_eq!(
            kit.type_scale,
            TypeRamp::new(FontFamily::System, base, ratio)
                .weights(FontWeight(regular), FontWeight(emphasis)),
            "{n}"
        );
        assert_eq!(kit.control_height, row.control_height, "{n}");
        assert_eq!(kit.elevation, row.elevation, "{n}");
        assert_eq!((kit.stroke.width, kit.stroke.contrast), row.stroke, "{n}");
        assert_eq!(
            (kit.focus_ring.width, kit.focus_ring.offset),
            row.focus_ring,
            "{n}"
        );
        assert_eq!(kit.focus_ring.color, None, "{n}");
        assert_eq!(kit.motion, MotionStyle::default(), "{n}: motion 1.0");
        let theme = kit.build_for(Platform::MacOS);
        assert_eq!(theme.metrics.radius_group, row.radius_group, "{n}");
        // §2.6 trait 1: a kit owns its window.
        assert_eq!(
            theme.window_background,
            Some(Color::Token(ColorToken::WindowBackground)),
            "{n}"
        );
        // GroupBorder is the kit's separator.
        assert_eq!(theme.colors.group_border, theme.colors.separator, "{n}");
    }
    // Only the house kit fits the platform's hit target.
    assert!(DesignKit::aluminium().fit_hit_target);
    assert_eq!(FocusRing::new(2.0, 2.0), DesignKit::aluminium().focus_ring);
}

/// §2.6 trait 3 and the layout table: 24, 8, 4, 24, 8, 8, 12 × 8, rows
/// 32 / 36 / 44, form rows 44, sidebar rows 32, `row_gap` 0, block margin
/// 24, times density.
#[test]
fn the_kit_layout_table_matches_wave4b_2_6() {
    let l = DesignKit::aluminium().build_for(Platform::MacOS).layout;
    assert_eq!(spacing(&l), [24.0, 24.0, 8.0, 4.0, 24.0, 8.0, 8.0]);
    assert_eq!((l.row_inset_horizontal, l.row_inset_vertical), (12.0, 8.0));
    assert_eq!(row_heights(&l), [32.0, 36.0, 44.0]);
    assert_eq!(l.form_row_min_height, 44.0);
    assert_eq!(l.sidebar_row_height, 32.0);
    assert_eq!(l.row_gap, 0.0);
    // Times density (Comfortable is × 1.15), rounded to whole points.
    let c = DesignKit::aluminium()
        .density(Density::Comfortable)
        .build_for(Platform::MacOS)
        .layout;
    assert_eq!(spacing(&c), [28.0, 28.0, 9.0, 5.0, 28.0, 9.0, 9.0]);
    assert_eq!(c.form_row_min_height, 51.0);
}

/// Acceptance "on the grid": for each kit at each density, every layout
/// spacing value is a whole number of points, and at `Regular` a multiple
/// of 4.
#[test]
fn every_kit_layout_value_is_on_the_grid() {
    for row in &KITS {
        for density in [Density::Compact, Density::Regular, Density::Comfortable] {
            let l = (row.kit)()
                .density(density)
                .build_for(Platform::MacOS)
                .layout;
            let mut values = spacing(&l).to_vec();
            values.extend([
                l.row_inset_horizontal,
                l.row_inset_vertical,
                l.row_height_small,
                l.row_height_regular,
                l.row_height_large,
                l.form_row_min_height,
                l.sidebar_row_height,
                l.row_gap,
                l.row_icon_size,
            ]);
            for v in values {
                assert_eq!(v, v.round(), "{} {density:?}: {v} is fractional", row.name);
                if density == Density::Regular {
                    assert_eq!(
                        v % 4.0,
                        0.0,
                        "{} at Regular: {v} is off the 4pt grid",
                        row.name
                    );
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Contrast

/// Acceptance: `contrast_issues` is empty for the three presets and the
/// four kits in light, dark and high contrast; the presets' native
/// exceptions are listed (run with `--nocapture` to print them with their
/// ratios). AccentText is at least 4.5:1 on the window for every kit and
/// for Fluent and Adwaita with the reference colours; macOS's is the only
/// AccentText exception.
#[test]
fn the_defaults_pass_the_contrast_assertion() {
    let presets = [
        (Theme::macos(), Platform::MacOS),
        (Theme::fluent(), Platform::Windows),
        (Theme::adwaita(), Platform::Linux),
    ];
    for (theme, platform) in &presets {
        let report = theme.contrast_report(*platform);
        assert!(
            report.issues.is_empty(),
            "{}: {:?}",
            theme.name,
            report.issues
        );
        for e in &report.native_exceptions {
            eprintln!("native exception, {}: {e}", theme.name);
        }
        let accent_text_waived = report
            .native_exceptions
            .iter()
            .any(|i| i.foreground == ColorToken::AccentText);
        assert_eq!(
            accent_text_waived,
            *platform == Platform::MacOS,
            "{}: only macOS waives AccentText",
            theme.name
        );
    }
    for row in &KITS {
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            let theme = (row.kit)().build_for(platform);
            let report = theme.contrast_report(platform);
            assert!(
                report.issues.is_empty() && report.native_exceptions.is_empty(),
                "{} on {platform:?}: {:?}",
                row.name,
                report.issues
            );
        }
    }
}

/// The macOS AccentText exception is the platform's own pairing: it is
/// waived only while AccentText is still `controlAccentColor`.
#[test]
fn the_macos_accent_text_exception_needs_the_presets_colour() {
    let edited = Theme::macos().with_color(ColorToken::AccentText, rgb(0x00, 0x7A, 0xFF));
    let report = edited.contrast_report(Platform::MacOS);
    assert!(report
        .issues
        .iter()
        .any(|i| i.foreground == ColorToken::AccentText
            && i.background == ColorToken::WindowBackground
            && i.appearance == Appearance::Light));
}

/// Task 3: with `Accent::System`, a kit's AccentText is the platform
/// preset's mapping.
#[test]
fn a_system_accent_kit_maps_accent_text_like_its_platform_preset() {
    let kit = DesignKit::aluminium().accent(Accent::System);
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        assert_eq!(
            kit.build_for(platform).colors.accent_text,
            Theme::for_platform(platform).colors.accent_text,
            "{platform:?}"
        );
    }
}

/// The new tokens are additive: appended at the end of `ColorToken::ALL`,
/// in this order, and `MetricToken::RadiusGroup` reads `radius_group`.
#[test]
fn the_new_tokens_are_appended_and_resolve() {
    let n = ColorToken::ALL.len();
    assert_eq!(
        &ColorToken::ALL[n - 2..],
        &[ColorToken::AccentText, ColorToken::GroupBorder]
    );
    let t = Theme::fluent();
    assert_eq!(t.metrics.get(MetricToken::RadiusGroup), 4.0);
    assert_eq!(
        Length::from(MetricToken::RadiusGroup).resolve(&Theme::adwaita()),
        12.0
    );
    assert_eq!(
        Length::from(Space::WindowMarginBlock).resolve(&Theme::adwaita()),
        24.0
    );
}

/// Every kit's text tokens read as body text (4.5:1) on every background
/// a label sits on, the sidebar included, in both appearances and in high
/// contrast: what the testkit's layout `contrast` check holds every
/// enabled label to, so a gallery or app in a kit has no contrast issues.
/// The tertiary label and placeholder included (the presets follow the
/// platform there, which may go below 4.5:1; see `CONTRAST_PAIRS`).
#[test]
fn every_kit_text_token_is_readable_on_every_label_background() {
    use super::kit::color_space::{composite, contrast_ratio};
    const TEXT: [ColorToken; 6] = [
        ColorToken::Label,
        ColorToken::SecondaryLabel,
        ColorToken::TertiaryLabel,
        ColorToken::Placeholder,
        ColorToken::Link,
        ColorToken::AccentText,
    ];
    const BACKGROUNDS: [ColorToken; 5] = [
        ColorToken::WindowBackground,
        ColorToken::ControlBackground,
        ColorToken::ElevatedBackground,
        ColorToken::GroupBackground,
        ColorToken::SidebarBackground,
    ];
    let mut failures = Vec::new();
    for row in &KITS {
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            let theme = (row.kit)().build_for(platform);
            for appearance in [Appearance::Light, Appearance::Dark] {
                for high_contrast in [false, true] {
                    let rgba = |token: ColorToken| match theme.resolve_with(
                        token,
                        appearance,
                        high_contrast,
                    ) {
                        ColorValue::Rgba(c) => Some(c),
                        _ => None,
                    };
                    let window =
                        rgba(ColorToken::WindowBackground).expect("a kit paints its window");
                    for bg in BACKGROUNDS {
                        let behind = composite(rgba(bg).expect("kit colour"), window);
                        for text in TEXT {
                            // A system colour (a system-accent kit's link)
                            // is the platform's to keep readable.
                            let Some(fg) = rgba(text) else { continue };
                            let ratio = contrast_ratio(composite(fg, behind), behind);
                            if ratio < 4.5 {
                                failures.push(format!(
                                    "{} {platform:?} {appearance:?} high contrast {high_contrast}: \
                                     {text:?} on {bg:?} is {ratio:.2}:1",
                                    row.name
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}

/// A link-style button's text is the accent's text variant, so it reads
/// at 4.5:1 on the window in every kit; the `Accent` fill it used only
/// reaches 3:1 there (2.8:1 to 3.6:1 in graphite and sorbet).
#[test]
fn a_link_button_reads_as_text_in_every_kit() {
    use super::kit::color_space::contrast_ratio;
    for row in &KITS {
        let theme = (row.kit)().build_for(Platform::MacOS);
        let text = theme
            .components
            .button
            .link
            .rest
            .foreground
            .expect("a colour");
        for appearance in [Appearance::Light, Appearance::Dark] {
            let rgba = |color: Color| match theme.resolve(color, appearance) {
                ColorValue::Rgba(c) => c,
                other => panic!("{other:?}"),
            };
            let ratio =
                contrast_ratio(rgba(text), rgba(Color::Token(ColorToken::WindowBackground)));
            assert!(ratio >= 4.5, "{} {appearance:?}: {ratio:.2}:1", row.name);
        }
    }
}
