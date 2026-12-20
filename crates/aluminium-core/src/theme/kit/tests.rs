//! Design kit tests: robustness over random kits, contrast, built-in kits,
//! serialisation.

use super::color_space::{contrast_ratio, to_oklch};
use super::*;
use crate::protocol::{Appearance, ColorValue, Rgba, SystemColor};
use crate::theme::{Color, ColorToken, ControlStyle, Idiom, Platform, Radius};

/// A small deterministic generator (xorshift64*), so the random kits are
/// the same on every run and a failure names a reproducible seed.
pub(super) struct Rng(u64);

impl Rng {
    pub(super) fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// Uniform in `lo..hi`.
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        let unit = (self.next() >> 40) as f32 / (1u64 << 24) as f32;
        lo + (hi - lo) * unit
    }

    fn byte(&mut self) -> u8 {
        (self.next() >> 56) as u8
    }

    pub(super) fn color(&mut self) -> Rgba {
        Rgba::rgb(self.byte(), self.byte(), self.byte())
    }

    fn chance(&mut self, one_in: u64) -> bool {
        self.next().is_multiple_of(one_in)
    }

    /// Usually in `lo..hi`, sometimes wildly out of range or not a number.
    fn wild(&mut self, lo: f32, hi: f32) -> f32 {
        match self.next() % 12 {
            0 => f32::NAN,
            1 => f32::INFINITY,
            2 => f32::NEG_INFINITY,
            3 => -self.range(0.0, 1e6),
            4 => self.range(hi, 1e6),
            _ => self.range(lo, hi),
        }
    }
}

/// A random kit. `sane` keeps every parameter in its documented range;
/// otherwise some are out of range, infinite or NaN.
pub(super) fn random_kit(rng: &mut Rng, sane: bool) -> DesignKit {
    let mut f = |lo: f32, hi: f32| {
        if sane {
            rng.range(lo, hi)
        } else {
            rng.wild(lo, hi)
        }
    };
    let (hue, chroma, contrast) = (f(0.0, 360.0), f(0.0, 0.08), f(0.0, 1.0));
    let (radius, density, base, ratio) = (f(0.0, 24.0), f(0.5, 2.0), f(9.0, 24.0), f(1.0, 1.6));
    let (height, stroke_w, stroke_c, speed) =
        (f(18.0, 48.0), f(0.5, 3.0), f(0.0, 1.0), f(0.25, 4.0));
    let (focus_w, focus_o) = (f(1.0, 4.0), f(-2.0, 4.0));
    let bezier = [f(0.0, 1.0), f(0.0, 1.0), f(0.0, 1.0), f(0.0, 1.0)];
    let mut kit = DesignKit::new("random");
    kit.accent = if rng.chance(8) {
        Accent::System
    } else {
        Accent::Seed(rng.color())
    };
    kit.neutral = Neutral {
        hue,
        chroma,
        contrast,
    };
    kit.status = StatusColors {
        danger: rng.chance(2).then(|| rng.color()),
        warning: rng.chance(2).then(|| rng.color()),
        success: rng.chance(2).then(|| rng.color()),
        info: rng.chance(2).then(|| rng.color()),
    };
    kit.radius = match rng.next() % 3 {
        0 => RadiusScale::sharp(),
        1 => RadiusScale::rounded(radius),
        _ => RadiusScale::pill(radius),
    };
    kit.density = match rng.next() % 4 {
        0 => Density::Compact,
        1 => Density::Regular,
        2 => Density::Comfortable,
        _ => Density::Factor(density),
    };
    kit.type_scale = TypeRamp::new(FontFamily::System, base, ratio).weights(
        FontWeight(rng.byte() as u16 * 4),
        FontWeight(rng.byte() as u16 * 4),
    );
    kit.control_height = height;
    kit.elevation = match rng.next() % 3 {
        0 => ElevationStyle::Flat,
        1 => ElevationStyle::Shadow,
        _ => ElevationStyle::Tinted,
    };
    kit.stroke = Stroke::new(stroke_w, stroke_c);
    kit.motion = MotionStyle::new(
        speed,
        Easing::CubicBezier(bezier[0], bezier[1], bezier[2], bezier[3]),
    );
    kit.focus_ring = FocusRing {
        width: focus_w,
        offset: focus_o,
        color: rng.chance(3).then(|| rng.color()),
        style: [
            crate::theme::FocusRingStyle::Outline,
            crate::theme::FocusRingStyle::TwoTone,
            crate::theme::FocusRingStyle::Inset,
        ][(rng.next() % 3) as usize],
    };
    kit.contrast = match rng.next() % 3 {
        0 => Contrast::Standard,
        1 => Contrast::High,
        _ => Contrast::System,
    };
    kit
}

/// Every concrete number a theme carries is finite.
fn assert_finite(theme: &Theme, seed: u64) {
    let m = &theme.metrics;
    let s = &m.spacing;
    let r = &m.radius;
    let numbers = [
        s.xxs,
        s.xs,
        s.sm,
        s.md,
        s.lg,
        s.xl,
        s.xxl,
        r.small,
        r.medium,
        r.large,
        r.xl,
        r.full,
        m.border_width,
        m.stroke.hairline,
        m.stroke.regular,
        m.stroke.strong,
        m.control_height_small,
        m.control_height_regular,
        m.control_height_large,
        m.focus_ring_width,
        m.focus_ring_offset,
        theme.layout.window_margin,
        theme.layout.control,
        theme.layout.min_hit_target,
    ];
    for n in numbers {
        assert!(n.is_finite() && n >= -4.0, "seed {seed}: {n} in {theme:?}");
    }
    for role in crate::theme::TextRole::ALL {
        let style = theme.type_scale.get(role);
        assert!(style.size.is_finite() && style.size >= 1.0, "seed {seed}");
        assert!(style.line_height >= style.size, "seed {seed}");
    }
}

/// Acceptance: for 1,000 random kits, `build()` never panics and
/// `validate()` either passes or names the failing pair.
#[test]
fn a_thousand_random_kits_build_and_validate() {
    for seed in 1..=1000u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let kit = random_kit(&mut rng, seed % 4 != 0);
        let theme = std::panic::catch_unwind(|| kit.build())
            .unwrap_or_else(|_| panic!("seed {seed}: build panicked for {kit:?}"));
        assert_finite(&theme, seed);
        // WS-9 Phase D: a group is more rounded than its controls (1.5× the
        // base radius, WAVE4B §2.6 trait 2), and square only in a sharp kit.
        // The one exception is a pill kit: its controls are fully rounded
        // (`medium` is `full`), which no container follows, so its groups
        // keep the 1.5× rule: between the small (½× base) and large (2×
        // base) steps, and never fully round.
        let r = &theme.metrics.radius;
        let group = theme.metrics.radius_group;
        match kit.radius.style {
            RadiusStyle::Sharp => assert_eq!(group, 0.0, "seed {seed}"),
            RadiusStyle::Rounded => assert!(
                group >= r.medium,
                "seed {seed}: radius_group {group} below the control radius {} for {kit:?}",
                r.medium
            ),
            RadiusStyle::Pill => {
                assert_eq!(
                    r.medium, r.full,
                    "seed {seed}: pill controls are fully rounded"
                );
                assert!(
                    r.small <= group && group <= r.large && group < r.full,
                    "seed {seed}: a pill kit's radius_group {group} is not 1.5× its base \
                     ({} to {})",
                    r.small,
                    r.large
                );
            }
        }
        assert!(theme.metrics.radius_group.is_finite(), "seed {seed}");
        for warning in kit.validate() {
            match warning {
                KitWarning::Contrast(issue) => {
                    // Names the pair, and the pair really is below its minimum.
                    assert!(issue.ratio < issue.minimum, "seed {seed}: {issue}");
                    assert!(
                        CONTRAST_PAIRS
                            .iter()
                            .any(|&(f, b, _)| f == issue.foreground && b == issue.background),
                        "seed {seed}: {issue}"
                    );
                    assert!(!issue.to_string().is_empty());
                }
                KitWarning::Parameter { name, .. } => assert!(!name.is_empty()),
                KitWarning::HitTarget {
                    control_height,
                    minimum,
                    ..
                } => assert!(control_height < minimum, "seed {seed}"),
            }
        }
    }
}

/// The generator chooses colours by contrast, so a kit whose parameters
/// are all in range and whose accent is a seed passes the contrast check,
/// whatever its seeds.
#[test]
fn in_range_seeded_kits_pass_the_contrast_check() {
    let mut failures = Vec::new();
    for seed in 1..=300u64 {
        let mut rng = Rng(seed.wrapping_mul(0xD1B5_4A32_D192_ED03) | 1);
        let mut kit = random_kit(&mut rng, true);
        if kit.accent == Accent::System {
            kit.accent = Accent::Seed(rng.color());
        }
        let warnings: Vec<_> = kit
            .validate()
            .into_iter()
            .filter(|w| matches!(w, KitWarning::Contrast(_)))
            .collect();
        if !warnings.is_empty() {
            failures.push(format!("seed {seed}: {}", warnings[0]));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// Out-of-range parameters are reported by name, with the value used.
#[test]
fn validate_names_out_of_range_parameters() {
    let kit = DesignKit::new("bad")
        .radius(RadiusScale::rounded(f32::NAN))
        .density(Density::Factor(9.0))
        .control_height(-3.0);
    let warnings = kit.validate();
    let named = |n: &str| {
        warnings
            .iter()
            .find_map(|w| match w {
                KitWarning::Parameter { name, used, .. } if *name == n => Some(*used),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no warning for {n}: {warnings:?}"))
    };
    assert_eq!(named("radius.base"), 6.0);
    assert_eq!(named("density"), 2.0);
    assert_eq!(named("control_height"), 16.0);
    let theme = kit.build();
    assert_eq!(theme.metrics.radius.medium, 6.0);
    assert_eq!(theme.metrics.control_height_regular, 32.0, "16 × density 2");
}

/// A kit whose fixed focus colour cannot be fixed by lightness alone is
/// still reported precisely: the pair, the appearance, the ratio.
#[test]
fn validate_names_the_failing_pair() {
    let mut theme = DesignKit::aluminium().build();
    // Make secondary text the window colour: an obvious failure.
    theme.colors.secondary_label = Color::Token(ColorToken::WindowBackground);
    let issues = theme.contrast_issues(Platform::MacOS);
    assert!(issues
        .iter()
        .any(|i| i.foreground == ColorToken::SecondaryLabel
            && i.background == ColorToken::WindowBackground
            && i.appearance == Appearance::Light
            && !i.high_contrast
            && (i.ratio - 1.0).abs() < 1e-6));
}

/// Acceptance: every built-in theme passes the contrast assertion in light,
/// dark and high contrast (`contrast_issues` checks all four
/// combinations), against its own platform's system colours.
#[test]
fn every_built_in_theme_passes_the_contrast_assertion() {
    // Built one at a time in the loop: ten themes held at once (with a
    // debug build's temporaries) overflow a test thread's 2 MB stack.
    let themes: [(fn() -> Theme, Platform); 10] = [
        (Theme::macos, Platform::MacOS),
        (Theme::fluent, Platform::Windows),
        (Theme::adwaita, Platform::Linux),
        (Theme::aluminium, Platform::MacOS),
        (|| DesignKit::aluminium().build(), Platform::Windows),
        (|| DesignKit::aluminium().build(), Platform::Linux),
        (|| DesignKit::fluent().build(), Platform::MacOS),
        (|| DesignKit::fluent().build(), Platform::Windows),
        (|| DesignKit::fluent().build(), Platform::Linux),
        (|| DesignKit::new("Default").build(), Platform::MacOS),
    ];
    for (theme, platform) in themes {
        let theme = theme();
        let issues = theme.contrast_issues(platform);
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
    }
    for kit in [DesignKit::aluminium(), DesignKit::fluent()] {
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            let contrast: Vec<_> = kit
                .validate_for(platform)
                .into_iter()
                .filter(|w| matches!(w, KitWarning::Contrast(_)))
                .collect();
            assert!(
                contrast.is_empty(),
                "{} on {platform:?}: {contrast:?}",
                kit.name
            );
        }
    }
}

/// Review ruling: body-size secondary text, links and text on accent or
/// selection need 4.5:1; 3:1 is only for large text and non-text UI.
/// Where a platform preset mirrors a native colour below that, the pair is
/// a documented exception, reported apart from the failures, and only for
/// that preset with its own colours.
#[test]
fn native_exceptions_are_explicit_and_only_for_the_platform_preset() {
    use ContrastClass as C;
    assert_eq!(C::SecondaryText.minimum(false), 4.5);
    assert_eq!(C::TextOnFill.minimum(false), 4.5);
    assert_eq!(C::LargeText.minimum(false), 3.0);
    assert_eq!(C::Graphic.minimum(false), 3.0);

    // macOS's secondary label (3.8:1) and white on its accent (4.0:1) are
    // reported as native exceptions, not passed silently.
    let report = Theme::macos().contrast_report(Platform::MacOS);
    assert!(report.issues.is_empty(), "{:?}", report.issues);
    let waived = |report: &ContrastReport, fg, bg| {
        report
            .native_exceptions
            .iter()
            .any(|i| i.foreground == fg && i.background == bg && i.native_exception.is_some())
    };
    assert!(waived(
        &report,
        ColorToken::SecondaryLabel,
        ColorToken::WindowBackground
    ));
    assert!(waived(&report, ColorToken::OnAccent, ColorToken::Accent));
    let adwaita = Theme::adwaita().contrast_report(Platform::Linux);
    assert!(adwaita.issues.is_empty(), "{:?}", adwaita.issues);
    assert!(waived(&adwaita, ColorToken::OnAccent, ColorToken::Accent));

    // Every documented exception is still needed by its preset.
    for e in NATIVE_EXCEPTIONS {
        let report = Theme::for_platform(e.platform).contrast_report(e.platform);
        assert!(
            report
                .native_exceptions
                .iter()
                .any(|i| i.native_exception == Some(e)),
            "{e:?} is no longer needed"
        );
    }

    // Another platform's check, an edited pair, or a kit with the very same
    // colours: failures, never exceptions.
    let elsewhere = Theme::macos().contrast_report(Platform::Linux);
    assert!(elsewhere.native_exceptions.is_empty());
    let edited = Theme::macos().with_color(
        ColorToken::SecondaryLabel,
        Color::adaptive(Rgba::rgb(128, 128, 128), Rgba::rgb(150, 150, 150)),
    );
    let edited = edited.contrast_report(Platform::MacOS);
    assert!(edited
        .issues
        .iter()
        .any(|i| i.foreground == ColorToken::SecondaryLabel));
    assert!(!waived(
        &edited,
        ColorToken::SecondaryLabel,
        ColorToken::WindowBackground
    ));
    // Built for Linux whatever the host: the kit is compared with
    // Adwaita's pair and checked as Linux (on Windows a system-accent kit
    // takes the system's text-on-accent colour instead).
    let system_accent = DesignKit::new("System accent").accent(Accent::System);
    let kit = system_accent.build_for(Platform::Linux);
    assert_eq!(
        Color::Token(ColorToken::OnAccent).terminal(&kit, false),
        Color::Token(ColorToken::OnAccent).terminal(&Theme::adwaita(), false),
        "same colours as Adwaita's pair"
    );
    let kit = kit.contrast_report(Platform::Linux);
    assert!(kit.native_exceptions.is_empty());
    assert!(kit
        .issues
        .iter()
        .any(|i| i.foreground == ColorToken::OnAccent && i.background == ColorToken::Accent));
    // And on every platform, its own: a kit never claims its preset's
    // exceptions, whatever colours it shares with the preset.
    for platform in [Platform::MacOS, Platform::Linux, Platform::Windows] {
        let report = system_accent.build_for(platform).contrast_report(platform);
        assert!(
            report.native_exceptions.is_empty(),
            "{platform:?}: {:?}",
            report.native_exceptions
        );
    }
}

/// The contrast check composites translucent colours before measuring, so
/// a translucent label is judged by what it looks like.
#[test]
fn the_contrast_check_composites_translucent_colours() {
    let theme = Theme::macos()
        .with_color(ColorToken::SecondaryLabel, Rgba::new(0, 0, 0, 20))
        .with_contrast(Contrast::Standard);
    let issue = theme
        .contrast_issues(Platform::MacOS)
        .into_iter()
        .find(|i| {
            i.foreground == ColorToken::SecondaryLabel
                && i.background == ColorToken::WindowBackground
                && i.appearance == Appearance::Light
        })
        .expect("8% black is far below 3:1");
    // 8% black over #ECECEC is about #DADADA: ~1.2:1, not black's 17:1.
    assert!(issue.ratio < 1.5, "{}", issue.ratio);
}

#[test]
fn on_accent_is_chosen_by_contrast() {
    let colour = |kit: DesignKit, token, appearance| match kit.build().resolve(token, appearance) {
        ColorValue::Rgba(c) => c,
        other => panic!("{other:?}"),
    };
    // A dark accent gets white text; a pale yellow one gets dark text.
    let navy = || DesignKit::new("navy").accent(Rgba::rgb(20, 30, 120));
    let white = Rgba::rgb(255, 255, 255);
    assert_eq!(
        colour(navy(), ColorToken::OnAccent, Appearance::Light),
        white
    );
    let lemon = || DesignKit::new("lemon").accent(Rgba::rgb(250, 230, 90));
    let on = colour(lemon(), ColorToken::OnAccent, Appearance::Light);
    assert_ne!(on, white);
    let accent = colour(lemon(), ColorToken::Accent, Appearance::Light);
    assert!(contrast_ratio(on, accent) >= 4.5);
    // The seed's hue survives the adjustment.
    let hue = to_oklch(accent).h;
    assert!(
        (hue - to_oklch(Rgba::rgb(250, 230, 90)).h).abs() < 8.0,
        "{hue}"
    );
}

#[test]
fn a_system_accent_maps_to_system_colours() {
    let theme = DesignKit::new("sys").accent(Accent::System).build();
    assert_eq!(theme.colors.accent, Color::System(SystemColor::Accent));
    assert_eq!(theme.colors.link, Color::System(SystemColor::Link));
    assert_eq!(
        theme.colors.selected_background,
        Color::System(SystemColor::SelectedContentBackground)
    );
    assert_eq!(theme.colors.focus_ring, Color::System(SystemColor::Accent));
}

#[test]
fn kits_change_appearance_not_behaviour() {
    let theme = DesignKit::fluent().build();
    // Built outside a core: the compiled-for platform's idiom.
    assert_eq!(theme.idiom, Idiom::for_platform(Platform::current()));
    assert_eq!(theme.control_style, ControlStyle::Themed);
}

#[test]
fn parameters_drive_their_token_groups() {
    let base = DesignKit::new("k");
    let built = base.build();
    // Density scales spacing, heights and layout.
    let compact = base.clone().density(Density::Compact).build();
    assert!(compact.metrics.spacing.lg < built.metrics.spacing.lg);
    assert!(compact.metrics.control_height_regular < built.metrics.control_height_regular);
    assert!(compact.layout.window_margin < built.layout.window_margin);
    // The radius scale: ½, 1, 2, 3 × base; sharp is square; pill rounds
    // controls fully.
    let r = base.clone().radius(RadiusScale::rounded(4.0)).build();
    let steps: Vec<f32> = Radius::ALL.iter().map(|&s| r.radius(s)).collect();
    assert_eq!(steps, [0.0, 2.0, 4.0, 8.0, 12.0, 999.0], "Fluent's scale");
    assert_eq!(
        base.clone()
            .radius(RadiusScale::sharp())
            .build()
            .radius(Radius::Large),
        0.0
    );
    assert_eq!(
        base.clone()
            .radius(RadiusScale::pill(6.0))
            .build()
            .radius(Radius::Medium),
        999.0
    );
    // The type ramp: body is the base; each title step multiplies by the
    // ratio.
    let t = base
        .clone()
        .type_scale(TypeRamp::new(FontFamily::Mono, 10.0, 1.5))
        .build();
    assert_eq!(t.type_scale.body.size, 10.0);
    assert_eq!(t.type_scale.title3.size, 15.0);
    assert_eq!(t.type_scale.title2.size, 23.0, "22.5 rounds up");
    assert_eq!(t.type_scale.body.family, FontFamily::Mono);
    // Elevation style.
    let flat = base.clone().elevation(ElevationStyle::Flat).build();
    assert!(flat.elevation.overlay.shadow.is_none());
    assert!(built.elevation.overlay.shadow.is_some());
    let tinted = base.clone().elevation(ElevationStyle::Tinted).build();
    assert!(tinted.elevation.dialog.shadow.is_none());
    assert_ne!(
        tinted.elevation.dialog.background,
        tinted.elevation.raised.background
    );
    // Stroke and focus.
    let s = base.clone().stroke(Stroke::new(1.5, 0.5)).build();
    assert_eq!(s.metrics.stroke.strong, 3.0);
    // Motion: speed divides durations.
    let fast = base
        .clone()
        .motion(MotionStyle::new(2.0, Easing::Linear))
        .build();
    assert_eq!(fast.motion.medium, std::time::Duration::from_millis(100));
    // Contrast mode carries through.
    assert_eq!(
        base.clone().contrast(Contrast::High).build().contrast,
        Contrast::High
    );
    // A neutral tint reaches the window background.
    let warm = base.clone().neutral(Neutral::tinted(60.0, 0.05)).build();
    assert_ne!(
        warm.colors.window_background,
        built.colors.window_background
    );
}

/// The high-contrast overrides a kit produces are stronger than the
/// standard colours.
#[test]
fn kit_high_contrast_overrides_are_stronger() {
    let theme = DesignKit::aluminium().build();
    for appearance in [Appearance::Light, Appearance::Dark] {
        let c = |token, high| match theme.resolve_with(token, appearance, high) {
            ColorValue::Rgba(c) => c,
            other => panic!("{other:?}"),
        };
        let bg = c(ColorToken::WindowBackground, false);
        for token in [
            ColorToken::Label,
            ColorToken::SecondaryLabel,
            ColorToken::StrongBorder,
        ] {
            assert!(
                contrast_ratio(c(token, true), bg) > contrast_ratio(c(token, false), bg),
                "{token:?} in {appearance:?}"
            );
        }
    }
}

#[test]
fn the_built_in_kits() {
    let a = DesignKit::aluminium().build();
    assert_eq!(a, Theme::aluminium());
    assert_eq!(a.name, "Aluminium");
    // On macOS; elsewhere raised to the platform's hit target (see
    // `the_aluminium_kit_fits_each_platforms_hit_target`).
    let mac = DesignKit::aluminium().build_for(Platform::MacOS);
    assert_eq!(mac.metrics.control_height_regular, 30.0);
    assert_eq!(a.type_scale.body.size, 14.0);
    let f = DesignKit::fluent().build();
    assert_eq!(f.name, "Fluent");
    assert_eq!(
        [
            f.radius(Radius::Small),
            f.radius(Radius::Medium),
            f.radius(Radius::Large),
            f.radius(Radius::Xl)
        ],
        [2.0, 4.0, 8.0, 12.0],
        "Fluent's radius tokens"
    );
    assert_eq!(f.metrics.control_height_regular, 32.0);
    assert_eq!(f.type_scale.body.size, 14.0);
    assert_eq!(f.motion.short, std::time::Duration::from_millis(83));
    assert_eq!(f.motion.medium, std::time::Duration::from_millis(167));
}

#[cfg(feature = "wire")]
mod serialisation {
    use super::*;

    fn kits() -> Vec<DesignKit> {
        let mut kits = vec![
            DesignKit::aluminium(),
            DesignKit::fluent(),
            DesignKit::graphite(),
            DesignKit::sorbet(),
            DesignKit::paper(),
            DesignKit::new("sys").accent(Accent::System),
        ];
        let mut rng = Rng(42);
        kits.extend((0..50).map(|_| random_kit(&mut rng, true)));
        kits
    }

    /// Acceptance: a kit round-trips through TOML.
    #[test]
    fn kits_round_trip_through_toml() {
        for kit in kits() {
            let text = kit.to_toml().expect("serialises");
            let back = DesignKit::from_toml(&text).expect("parses");
            assert_eq!(back, kit, "{text}");
            assert_eq!(back.build(), kit.build());
        }
    }

    /// Acceptance: a kit round-trips through the wire encoding.
    #[test]
    fn kits_round_trip_through_the_wire_encoding() {
        use crate::runtime::tree::wire::{decode, encode};
        for kit in kits() {
            let bytes = encode(&kit).expect("encodes");
            let back: DesignKit = decode(&bytes).expect("decodes");
            assert_eq!(back, kit);
        }
    }

    #[test]
    fn a_partial_toml_kit_takes_defaults() {
        let kit = DesignKit::from_toml(
            r##"
            name = "Tangerine"
            accent = "#E8590C"
            density = "comfortable"

            [radius]
            base = 10.0

            [type_scale]
            ratio = 1.25
            "##,
        )
        .expect("parses");
        assert_eq!(kit.name, "Tangerine");
        assert_eq!(kit.accent, Accent::Seed(Rgba::rgb(0xE8, 0x59, 0x0C)));
        assert_eq!(kit.density, Density::Comfortable);
        assert_eq!(kit.radius, RadiusScale::rounded(10.0));
        assert_eq!(kit.type_scale.ratio, 1.25);
        assert_eq!(kit.type_scale.base, TypeRamp::default().base);
        assert_eq!(kit.elevation, DesignKit::default().elevation);
        let sys = DesignKit::from_toml("accent = \"system\"\ndensity = { factor = 1.1 }").unwrap();
        assert_eq!(sys.accent, Accent::System);
        assert_eq!(sys.density, Density::Factor(1.1));
    }

    #[test]
    fn bad_toml_is_an_error_not_a_panic() {
        for bad in [
            "accent = \"blue\"",
            "accent = \"#12345\"",
            "accent = \"#GGGGGG\"",
            "density = \"dense\"",
            "[radius]\nbase = \"ten\"",
            "name = ",
        ] {
            assert!(DesignKit::from_toml(bad).is_err(), "{bad}");
        }
    }
}

/// Review finding: `validate()` names a failing pair itself (not only
/// `Theme::contrast_issues`). A system accent is a real case: the kit's
/// light-mode link colours are tuned for a light window, so on Windows'
/// high-contrast (Aquatic, dark) window the system link colour beside them
/// is 1.33:1. Text on the system accent used to be the other case (white on
/// Aquatic's #8EE3F0, 1.46:1); on Windows the kit now takes the platform's
/// text-on-accent colour (R5-W10), so that pair passes.
#[test]
fn validate_reports_a_failing_pair_of_a_system_accent_kit() {
    let kit = DesignKit::aluminium().accent(Accent::System);
    let warnings = kit.validate_for(Platform::Windows);
    let issue = warnings
        .iter()
        .find_map(|w| match w {
            KitWarning::Contrast(i)
                if i.foreground == ColorToken::Link
                    && i.background == ColorToken::WindowBackground =>
            {
                Some(*i)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no Link on WindowBackground warning: {warnings:?}"));
    assert!(issue.high_contrast);
    assert!((issue.ratio - 1.33).abs() < 0.01, "{issue}");
    assert!(
        issue.native_exception.is_none(),
        "kits never get exceptions"
    );
    assert!(
        !warnings.iter().any(|w| matches!(w, KitWarning::Contrast(i)
            if i.foreground == ColorToken::OnAccent && i.background == ColorToken::Accent)),
        "text on the system accent is the platform's: {warnings:?}"
    );
    // The same kit with its own accent passes.
    let seeded = DesignKit::aluminium().validate_for(Platform::Windows);
    assert!(
        !seeded.iter().any(|w| matches!(w, KitWarning::Contrast(_))),
        "{seeded:?}"
    );
}

/// Review finding: the built theme's minimum hit target is the platform's,
/// not the kit's own (possibly shrunken) control, and `validate` warns when
/// the controls are shorter than it.
#[test]
fn undersized_controls_are_reported_against_the_platform_minimum() {
    let kit = DesignKit::aluminium()
        .fit_hit_target(false)
        .density(Density::Factor(0.5))
        .control_height(16.0);
    // Fitted, the same kit's controls are raised to the minimum instead.
    let fitted = kit.clone().fit_hit_target(true).build_for(Platform::MacOS);
    assert_eq!(fitted.metrics.control_height_regular, 20.0);
    let theme = kit.build();
    assert_eq!(
        theme.layout.min_hit_target,
        crate::theme::LayoutMetrics::for_platform(Platform::current()).min_hit_target
    );
    let warnings = kit.validate_for(Platform::MacOS);
    assert!(
        warnings.contains(&KitWarning::HitTarget {
            platform: Platform::MacOS,
            control_height: 8.0,
            minimum: 20.0,
        }),
        "{warnings:?}"
    );
    let hit = |kit: &DesignKit, platform| {
        kit.validate_for(platform)
            .into_iter()
            .any(|w| matches!(w, KitWarning::HitTarget { .. }))
    };
    // Without `fit_hit_target`, Aluminium's 30pt controls meet macOS's
    // 20pt minimum but not Windows' 32 or GNOME's 34.
    let unfitted = DesignKit::aluminium().fit_hit_target(false);
    assert!(!hit(&unfitted, Platform::MacOS));
    assert!(hit(&unfitted, Platform::Windows));
    assert!(hit(&unfitted, Platform::Linux));
    assert!(!hit(&DesignKit::fluent(), Platform::Windows));
}

/// Coordinator decision: `DesignKit::aluminium()`'s regular control is
/// max(30, the platform's minimum hit target): 30pt on macOS, 32 on
/// Windows, 34 on GNOME. So the built-in kit validates on every platform.
#[test]
fn the_aluminium_kit_fits_each_platforms_hit_target() {
    let kit = DesignKit::aluminium();
    for (platform, height) in [
        (Platform::MacOS, 30.0),
        (Platform::Windows, 32.0),
        (Platform::Linux, 34.0),
    ] {
        let theme = kit.build_for(platform);
        assert_eq!(theme.metrics.control_height_regular, height, "{platform:?}");
        assert_eq!(
            theme.layout.min_hit_target,
            crate::theme::LayoutMetrics::for_platform(platform).min_hit_target
        );
        assert_eq!(theme.idiom, Idiom::for_platform(platform));
        assert!(
            kit.validate_for(platform).is_empty(),
            "{platform:?}: {:?}",
            kit.validate_for(platform)
        );
    }
    // A taller kit is left alone.
    let tall = DesignKit::aluminium().control_height(40.0);
    assert_eq!(
        tall.build_for(Platform::Linux)
            .metrics
            .control_height_regular,
        40.0
    );
}

/// Review finding: font weights outside 1–1000 are clamped with a
/// warning, like every other parameter.
#[test]
fn clamped_font_weights_are_reported() {
    use crate::theme::FontWeight;
    let kit = DesignKit::new("weights").type_scale(
        TypeRamp::new(crate::protocol::FontFamily::System, 14.0, 1.2)
            .weights(FontWeight(65535), FontWeight(0)),
    );
    let warnings = kit.validate_for(Platform::MacOS);
    for (name, value, used) in [
        ("type_scale.regular", 65535.0, 1000.0),
        ("type_scale.emphasis", 0.0, 1.0),
    ] {
        assert!(
            warnings.contains(&KitWarning::Parameter { name, value, used }),
            "{name}: {warnings:?}"
        );
    }
    let theme = kit.build();
    assert_eq!(theme.type_scale.body.weight, FontWeight(1000));
    assert_eq!(theme.type_scale.headline.weight, FontWeight(1));
}

/// §4.1: the focus ring has a style, which reaches the theme's metrics.
#[test]
fn the_focus_ring_style_reaches_the_theme() {
    use crate::theme::FocusRingStyle as S;
    assert_eq!(
        DesignKit::aluminium().build().metrics.focus_ring_style,
        S::Outline
    );
    assert_eq!(
        DesignKit::fluent().build().metrics.focus_ring_style,
        S::TwoTone
    );
    assert_eq!(Theme::fluent().metrics.focus_ring_style, S::TwoTone);
    assert_eq!(Theme::macos().metrics.focus_ring_style, S::Outline);
    assert_eq!(Theme::adwaita().metrics.focus_ring_style, S::Outline);
    let inset = DesignKit::aluminium().focus_ring(FocusRing::new(2.0, 0.0).with_style(S::Inset));
    assert_eq!(inset.build().metrics.focus_ring_style, S::Inset);
}

/// Review round 2: an exception needs the preset's colours as composited
/// over their actual backdrop. A black window behind macOS's translucent
/// group background leaves the group token unchanged but makes secondary
/// text unreadable on it: a failure, not a native exception.
#[test]
fn a_native_exception_needs_the_presets_composited_colours() {
    let theme = Theme::macos().with_color(ColorToken::WindowBackground, Rgba::rgb(0, 0, 0));
    let report = theme.contrast_report(Platform::MacOS);
    let pair = |i: &&ContrastIssue| {
        i.foreground == ColorToken::SecondaryLabel
            && i.background == ColorToken::GroupBackground
            && i.appearance == Appearance::Light
            && !i.high_contrast
    };
    let issue = report
        .issues
        .iter()
        .find(pair)
        .unwrap_or_else(|| panic!("not a failure: {report:?}"));
    assert!((issue.ratio - 1.0).abs() < 0.01, "{issue}");
    assert!(issue.native_exception.is_none());
    assert!(!report.native_exceptions.iter().any(|i| pair(&i)));
}

// R5-W10: high contrast must not lower contrast on Windows when the app
// (or a test driver) asks for it with no system contrast theme shown.

#[test]
fn windows_high_contrast_is_also_checked_without_a_contrast_theme() {
    // Text on the accent mapped to the window colour: readable on a
    // contrast theme's Highlight (Aquatic), 4.0:1 on the user's accent.
    // The theme is not the Windows preset, so an app's request for high
    // contrast turns its high-contrast colours on with no contrast theme.
    let mut theme = Theme::fluent().with_high_contrast_color(
        ColorToken::OnAccent,
        Color::System(crate::protocol::SystemColor::WindowBackground),
    );
    theme.native_palette = None;
    let issues = theme.contrast_issues(Platform::Windows);
    assert!(
        issues.iter().any(|i| i.foreground == ColorToken::OnAccent
            && i.background == ColorToken::Accent
            && i.high_contrast
            && !i.system_contrast),
        "{issues:?}"
    );
    assert!(
        !issues
            .iter()
            .any(|i| i.foreground == ColorToken::OnAccent && i.system_contrast),
        "a contrast theme pairs it fine: {issues:?}"
    );
    // The Windows preset follows the OS contrast theme (W6-S2b): without
    // one it shows its standard colours, so that model passes too.
    theme.native_palette = Some(Platform::Windows);
    let issues = theme.contrast_issues(Platform::Windows);
    assert!(
        !issues.iter().any(|i| i.foreground == ColorToken::OnAccent),
        "{issues:?}"
    );
    // The other platforms have one high-contrast model.
    assert!(theme
        .contrast_report(Platform::MacOS)
        .issues
        .iter()
        .chain(&theme.contrast_report(Platform::MacOS).native_exceptions)
        .all(|i| !i.high_contrast || i.system_contrast));
}

/// The selection pill takes the text colour on the selection under high
/// contrast, so the checker holds that pair: a theme that puts the plain
/// text colour there (the pill's colour before R5-W10's fix, about 2.4:1 on
/// the dark accent shade) is reported on Windows, under a contrast theme and (for a theme that
/// does not follow the OS one) without.
/// The Fluent preset's own pair passes in every model.
#[test]
fn the_selection_pill_pair_is_checked_at_high_contrast() {
    let pair = |theme: &Theme| {
        theme
            .contrast_issues(Platform::Windows)
            .into_iter()
            .filter(|i| {
                i.foreground == ColorToken::SelectedLabel
                    && i.background == ColorToken::SelectedBackground
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(pair(&Theme::fluent()), vec![]);
    let mut plain = Theme::fluent().with_high_contrast_color(
        ColorToken::SelectedLabel,
        Color::System(crate::protocol::SystemColor::Label),
    );
    // The Windows preset follows the OS contrast theme, so the pair is
    // held there: WindowText on Highlight.
    let issues = pair(&plain);
    assert!(
        issues.iter().any(|i| i.high_contrast && i.system_contrast),
        "{issues:?}"
    );
    // A theme that does not follow it is also held without one.
    plain.native_palette = None;
    let issues = pair(&plain);
    assert!(
        issues.iter().any(|i| i.high_contrast && !i.system_contrast),
        "{issues:?}"
    );
}

#[test]
fn fluent_text_on_accent_and_selection_stays_the_systems_at_high_contrast() {
    use crate::protocol::SystemColor;
    let theme = Theme::fluent().with_contrast(crate::theme::Contrast::High);
    for (token, system) in [
        (ColorToken::OnAccent, SystemColor::TextOnAccent),
        (ColorToken::SelectedLabel, SystemColor::SelectedContentText),
    ] {
        for appearance in [Appearance::Light, Appearance::Dark] {
            assert_eq!(
                Color::Token(token).resolve_at(&theme, appearance, true),
                crate::protocol::ColorValue::System(system),
                "{token:?} {appearance:?}"
            );
        }
    }
}

/// Wave 5 R5-W19: placeholder text is checked on the field it sits in, at
/// 4.5:1. Comctl32's fixed cue-banner grey (#575757), measured at 1.6:1 to
/// 1.9:1 on Windows' dark fields, is reported; Fluent's own placeholder
/// (`TextFillColorSecondary`, `GrayText` in a contrast theme) passes in
/// light, dark and high contrast.
#[test]
fn a_placeholder_that_fades_into_its_field_is_reported() {
    let pair = |theme: &Theme| -> Vec<_> {
        theme
            .contrast_issues(Platform::Windows)
            .into_iter()
            .filter(|i| {
                i.foreground == ColorToken::Placeholder
                    && i.background == ColorToken::ControlBackground
            })
            .collect()
    };
    assert_eq!(pair(&Theme::fluent()), vec![]);
    let grey = Theme::fluent().with_color(ColorToken::Placeholder, Rgba::rgb(87, 87, 87));
    let issues = pair(&grey);
    assert!(
        issues
            .iter()
            .any(|i| i.appearance == Appearance::Dark && !i.high_contrast && i.ratio < 2.0),
        "{issues:?}"
    );
    assert!(
        issues.iter().any(|i| i.high_contrast),
        "and under high contrast: {issues:?}"
    );
}
