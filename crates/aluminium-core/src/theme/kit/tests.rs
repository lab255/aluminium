//! Design kit tests: robustness over random kits, contrast, built-in kits,
//! serialisation.

use super::color_space::{contrast_ratio, to_oklch};
use super::*;
use crate::protocol::{Appearance, ColorValue, SystemColor};
use crate::theme::{Color, ColorToken, ControlStyle, Idiom, Platform, Radius};

/// A small deterministic generator (xorshift64*), so the random kits are
/// the same on every run and a failure names a reproducible seed.
struct Rng(u64);

impl Rng {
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

    fn color(&mut self) -> Rgba {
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
fn random_kit(rng: &mut Rng, sane: bool) -> DesignKit {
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
        let warnings = kit.validate();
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
    let themes = [
        (Theme::macos(), Platform::MacOS),
        (Theme::fluent(), Platform::Windows),
        (Theme::adwaita(), Platform::Linux),
        (Theme::aluminium(), Platform::MacOS),
        (DesignKit::aluminium().build(), Platform::Windows),
        (DesignKit::aluminium().build(), Platform::Linux),
        (DesignKit::fluent().build(), Platform::MacOS),
        (DesignKit::fluent().build(), Platform::Windows),
        (DesignKit::fluent().build(), Platform::Linux),
        (DesignKit::new("Default").build(), Platform::MacOS),
    ];
    for (theme, platform) in themes {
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
        assert!(
            kit.validate().is_empty(),
            "{}: {:?}",
            kit.name,
            kit.validate()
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
    assert_eq!(a.metrics.control_height_regular, 30.0);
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
