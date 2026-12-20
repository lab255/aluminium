//! Text reads in every state: every pairing of text and fill the themed
//! tier and the components draw, at rest, hovered, pressed and selected.
//!
//! A state is solved like a resting colour, never washed over one and
//! hoped for. The web design system holds its tokens to the same matrix.

use super::color_space::{composite, contrast_ratio, with_alpha};
use super::tests::{random_kit, Rng};
use super::*;
use crate::protocol::{Appearance, ColorValue, SystemColor};
use crate::theme::{Color, ColorToken as T};

/// The house accent, two brand colours, and the hard cases: yellow, mid
/// grey, nearly white, nearly black.
const ACCENTS: [Rgba; 10] = [
    Rgba::rgb(0x3A, 0x5A, 0xD8),
    Rgba::rgb(0x24, 0x56, 0xE6),
    Rgba::rgb(0x1C, 0x79, 0xC4),
    Rgba::rgb(0xE8, 0x59, 0x0C),
    Rgba::rgb(0xFF, 0xD4, 0x00),
    Rgba::rgb(0x80, 0x80, 0x80),
    Rgba::rgb(0xF4, 0xF1, 0xEA),
    Rgba::rgb(0x10, 0x10, 0x14),
    Rgba::rgb(0xFF, 0x3B, 0x6B),
    Rgba::rgb(0x00, 0xA8, 0x6B),
];

/// The weakest accent tint secondary text is solved on. A stronger one is
/// used only where the text stays close to its resting colour.
const TINT: f64 = 0.06;

fn built_in_kits() -> [DesignKit; 6] {
    [
        DesignKit::aluminium(),
        DesignKit::fluent(),
        DesignKit::graphite(),
        DesignKit::sorbet(),
        DesignKit::paper(),
        DesignKit::new("Default"),
    ]
}

/// Every pairing of `kit` below its minimum, described.
fn failures(kit: &DesignKit) -> Vec<String> {
    let theme = kit.build_for(Platform::MacOS);
    let mut failures = Vec::new();
    for appearance in [Appearance::Light, Appearance::Dark] {
        for high in [false, true] {
            let min = if high { 7.0 } else { 4.5 };
            let rgba = |color: Color| match theme.resolve_with(color, appearance, high) {
                ColorValue::Rgba(c) => c,
                other => panic!("a seeded kit has no system colours: {other:?}"),
            };
            let c = |token: T| rgba(Color::Token(token));
            let mut check = |text: T, fill: Rgba, min: f64, place: &str| {
                let ratio = contrast_ratio(composite(c(text), fill), fill);
                if ratio < min {
                    failures.push(format!(
                        "{} {appearance:?} high {high}: {text:?} on {place}: {ratio:.2}",
                        kit.name
                    ));
                }
            };
            let washes = [
                ("at rest", None),
                ("hovered", Some(c(T::FillHover))),
                ("pressed", Some(c(T::FillPressed))),
            ];
            let window = c(T::WindowBackground);
            let mut surfaces: Vec<(String, Rgba)> = [
                T::WindowBackground,
                T::ControlBackground,
                T::ElevatedBackground,
                T::GroupBackground,
                T::SidebarBackground,
            ]
            .map(|token| (format!("{token:?}"), composite(c(token), window)))
            .into();
            let e = &theme.elevation;
            for (name, level) in [
                ("raised", e.raised),
                ("overlay", e.overlay),
                ("dialog", e.dialog),
            ] {
                let fill = level.background.expect("a kit fills its levels");
                surfaces.push((name.into(), composite(rgba(fill), window)));
            }
            for (name, surface) in &surfaces {
                let tinted = composite(with_alpha(c(T::Accent), TINT), *surface);
                for (state, wash) in washes {
                    let on = |bg| wash.map_or(bg, |w| composite(w, bg));
                    // Rows, menu items, tabs, links, plain and destructive
                    // buttons, error messages.
                    for text in [
                        T::Label,
                        T::SecondaryLabel,
                        T::AccentText,
                        T::Link,
                        T::Danger,
                        T::Warning,
                        T::Success,
                        T::Info,
                    ] {
                        check(text, on(*surface), min, &format!("{name} {state}"));
                    }
                    // A soft selection.
                    for text in [T::Label, T::SecondaryLabel] {
                        check(text, on(tinted), min, &format!("tinted {name} {state}"));
                    }
                    // A segment on a segmented control's own wash.
                    let trough = composite(c(T::FillHover), *surface);
                    check(T::Label, on(trough), min, &format!("{name} trough {state}"));
                }
                if high && appearance == Appearance::Light {
                    let trough = composite(with_alpha(c(T::Label), 0.20), *surface);
                    check(T::SecondaryLabel, trough, min, &format!("{name} trough"));
                }
            }
            for (text, background) in [
                (T::Danger, T::DangerBackground),
                (T::Warning, T::WarningBackground),
                (T::Success, T::SuccessBackground),
                (T::Info, T::InfoBackground),
            ] {
                for (state, wash) in washes {
                    let bg = composite(c(background), window);
                    let bg = wash.map_or(bg, |w| composite(w, bg));
                    check(text, bg, min, &format!("{background:?} {state}"));
                    check(T::Label, bg, min, &format!("{background:?} {state}"));
                }
            }
            // Solid fills: a prominent button, a selected row.
            for (text, fill) in [
                (T::OnAccent, T::Accent),
                (T::SelectedLabel, T::SelectedBackground),
            ] {
                check(text, c(fill), min, &format!("{fill:?}"));
            }
            // The accent is also a checkbox's and a slider's fill.
            check(T::Accent, window, 3.0, "the window, as a graphic");
            // A prominent destructive button, which solves its fill further
            // at high contrast (see `controls::button`).
            let destructive = theme.components.button.destructive;
            let label = rgba(destructive.foreground.expect("a kit sets the text"));
            let mut fill = rgba(destructive.background.expect("a kit sets the fill"));
            if high {
                fill = readable(fill, &[label], 7.1);
            }
            let ratio = contrast_ratio(label, fill);
            if ratio < min {
                failures.push(format!("{}: destructive {ratio:.2}:1", kit.name));
            }
            for (name, surface) in &surfaces {
                let ratio = contrast_ratio(fill, *surface);
                if ratio < 3.0 {
                    failures.push(format!("{}: destructive on {name} {ratio:.2}:1", kit.name));
                }
            }
            // A state is also one you can see.
            let contrast = |wash| contrast_ratio(composite(wash, window), window);
            let (hover, pressed) = (contrast(c(T::FillHover)), contrast(c(T::FillPressed)));
            assert!(
                hover > 1.05 && pressed > hover + 0.02,
                "{}: the washes are indistinguishable: {hover:.3}, {pressed:.3}",
                kit.name
            );
        }
    }
    failures
}

#[test]
fn text_reads_in_every_state_of_every_kit_and_accent() {
    let mut all = Vec::new();
    for kit in built_in_kits() {
        all.extend(failures(&kit));
        for accent in ACCENTS {
            let name = format!("{} {accent:?}", kit.name);
            all.extend(failures(&kit.clone().name(name).accent(accent)));
        }
    }
    assert!(
        all.is_empty(),
        "{} failures:\n{}",
        all.len(),
        all.join("\n")
    );
}

/// Whatever the seeds, status colours and neutrals, as long as they are in
/// range.
#[test]
fn text_reads_in_every_state_of_random_kits() {
    let mut all = Vec::new();
    for seed in 1..=150u64 {
        let mut rng = Rng::new(seed.wrapping_mul(0xA076_1D64_78BD_642F) | 1);
        let mut kit = random_kit(&mut rng, true).name(format!("seed {seed}"));
        // The built theme's own mode would hide the standard palette.
        kit.contrast = Contrast::System;
        if kit.accent == Accent::System {
            kit.accent = Accent::Seed(rng.color());
        }
        all.extend(failures(&kit));
    }
    assert!(
        all.is_empty(),
        "{} failures:\n{}",
        all.len(),
        all.join("\n")
    );
}

/// High contrast keeps an accent's label where it can. Where a light accent
/// under a dark label would fade into a light window, the label turns white
/// and the accent darkens, so the fill keeps both 7:1 and 3:1.
#[test]
fn a_high_contrast_accent_keeps_its_label_and_stays_visible() {
    let at = |kit: &DesignKit, token, appearance, high| match kit
        .build_for(Platform::MacOS)
        .resolve_with(token, appearance, high)
    {
        ColorValue::Rgba(c) => c,
        other => panic!("{other:?}"),
    };
    let white = Rgba::rgb(255, 255, 255);
    for (kit, flips) in [(DesignKit::aluminium(), false), (DesignKit::sorbet(), true)] {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let standard = at(&kit, T::OnAccent, appearance, false);
            let high = at(&kit, T::OnAccent, appearance, true);
            if flips && appearance == Appearance::Light {
                assert_ne!(standard, white, "{}", kit.name);
                assert_eq!(high, white, "{}", kit.name);
            } else {
                assert_eq!(high, standard, "{} {appearance:?}", kit.name);
            }
        }
    }
}

/// A system accent is the platform's at every contrast: the kit overrides
/// neither it nor the text on it.
#[test]
fn a_system_accent_is_left_to_the_platform_at_high_contrast() {
    for kit in built_in_kits() {
        let theme = kit.accent(Accent::System).build_for(Platform::MacOS);
        for token in [
            T::Accent,
            T::OnAccent,
            T::SelectedBackground,
            T::SelectedLabel,
            T::AccentText,
            T::Link,
            T::FocusRing,
        ] {
            assert_eq!(theme.high_contrast.get(token), None, "{token:?}");
        }
        assert_eq!(theme.colors.accent, Color::System(SystemColor::Accent));
    }
}

/// Every built-in kit passes the contrast assertion on every platform, in
/// light and dark at both contrasts, and high contrast never lowers a
/// checked pair's contrast: each pair measures at least what it does at
/// standard contrast (composited as `contrast_issues` composites).
#[test]
fn every_built_in_kit_passes_contrast_and_high_contrast_never_lowers_it() {
    for kit in built_in_kits() {
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            let theme = kit.build_for(platform);
            let issues = theme.contrast_issues(platform);
            assert!(
                issues.is_empty(),
                "{} on {platform:?}: {issues:?}",
                kit.name
            );
            for appearance in [Appearance::Light, Appearance::Dark] {
                let ratio = |fg: T, bg: T, high: bool| {
                    let rgba = |token: T| match theme.resolve_with(token, appearance, high) {
                        ColorValue::Rgba(c) => c,
                        ColorValue::System(s) => {
                            reference_system_color(platform, s, appearance, false)
                        }
                    };
                    let base = match appearance {
                        Appearance::Dark => Rgba::rgb(0, 0, 0),
                        _ => Rgba::rgb(255, 255, 255),
                    };
                    let window = composite(rgba(T::WindowBackground), base);
                    let bg = match bg {
                        T::WindowBackground => window,
                        bg => composite(rgba(bg), window),
                    };
                    contrast_ratio(composite(rgba(fg), bg), bg)
                };
                for &(fg, bg, _) in CONTRAST_PAIRS {
                    let (standard, high) = (ratio(fg, bg, false), ratio(fg, bg, true));
                    assert!(
                        high + 1e-3 >= standard,
                        "{} on {platform:?} {appearance:?}: {fg:?} on {bg:?} is \
                         {standard:.2}:1, {high:.2}:1 at high contrast",
                        kit.name
                    );
                }
            }
        }
    }
}
