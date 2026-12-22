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
/// light and dark at both contrasts.
#[test]
fn every_built_in_kit_passes_contrast_on_every_platform() {
    for kit in built_in_kits() {
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            let issues = kit.build_for(platform).contrast_issues(platform);
            assert!(
                issues.is_empty(),
                "{} on {platform:?}: {issues:?}",
                kit.name
            );
        }
    }
}

/// The pairs a Windows contrast theme defines itself, as system colours
/// (text, background): the user's chosen colours, which an app must draw
/// exactly. Under a contrast theme a pair drawn in one of them may read a
/// little less than the standard palette's (white on Aquatic's #202020 is
/// 16.29:1, the light standard's #1B1B1B on white 16.65:1); nothing else
/// may.
const OS_CONTRAST_THEME_PAIRS: [(SystemColor, SystemColor); 5] = [
    (SystemColor::Label, SystemColor::WindowBackground),
    (SystemColor::Label, SystemColor::ControlBackground),
    (
        SystemColor::SelectedContentText,
        SystemColor::SelectedContentBackground,
    ),
    (SystemColor::Link, SystemColor::WindowBackground),
    (SystemColor::Link, SystemColor::ControlBackground),
];

/// High contrast never lowers contrast, in any built-in theme: every pair
/// `contrast_issues` checks measures at least as much under each of its
/// high-contrast models (a contrast theme's system colours, and on Windows
/// also the ordinary ones under an app asking for more contrast) as at
/// standard contrast. The platform presets on their own platforms, and
/// every built-in kit on every platform, light and dark; measured as
/// `contrast_issues` measures.
#[test]
fn high_contrast_never_lowers_contrast_in_a_built_in_theme() {
    use super::contrast::contrast_models;
    let mut themes: Vec<(String, Theme, Platform)> =
        [Platform::MacOS, Platform::Windows, Platform::Linux]
            .into_iter()
            .map(|p| (format!("preset {p:?}"), Theme::for_platform(p), p))
            .collect();
    for kit in built_in_kits() {
        for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
            themes.push((kit.name.clone(), kit.build_for(platform), platform));
        }
    }
    let mut lowered = Vec::new();
    for (name, theme, platform) in themes {
        for appearance in [Appearance::Light, Appearance::Dark] {
            for &(fg, bg, _) in CONTRAST_PAIRS {
                let ratio = |model| theme.measured_contrast(platform, appearance, model, fg, bg);
                let standard = ratio((false, false));
                // Both colours one of a contrast theme's own pairs, under
                // its system colours.
                let os_pair = |model: (bool, bool)| {
                    let system = |token| match theme.resolve_with(token, appearance, true) {
                        ColorValue::System(s) => Some(s),
                        ColorValue::Rgba(_) => None,
                    };
                    platform == Platform::Windows
                        && model == (true, true)
                        && theme.high_contrast_follows_os()
                        && matches!((system(fg), system(bg)), (Some(f), Some(b))
                            if OS_CONTRAST_THEME_PAIRS.contains(&(f, b)))
                };
                for model in contrast_models(platform).into_iter().filter(|m| m.0) {
                    let high = ratio(model);
                    if high + 1e-3 < standard && !os_pair(model) {
                        lowered.push(format!(
                            "{name} on {platform:?} {appearance:?} (system colours of a \
                             contrast theme: {}): {fg:?} on {bg:?} {standard:.2}:1 -> {high:.2}:1",
                            model.1
                        ));
                    }
                }
            }
        }
    }
    assert!(lowered.is_empty(), "{}", lowered.join("\n"));
}

/// A calendar's day (`calendar_day`, W6-K1) reads in every state that can
/// be chosen, in every preset and built-in kit on every platform, light
/// and dark at every contrast, on a card and on the calendar's popup; the
/// focused day's ring can be seen, on the chosen day's fill too. A day that
/// cannot be chosen is exempt, as disabled controls are.
#[test]
fn a_calendar_day_reads_in_every_state_of_every_theme() {
    use super::contrast::{contrast_models, reference_system_color};
    use crate::theme::{ControlState, FocusRingStyle};
    let platforms = [Platform::MacOS, Platform::Windows, Platform::Linux];
    let mut themes: Vec<(String, Theme, Platform)> = platforms
        .into_iter()
        .map(|p| ("preset".to_owned(), Theme::for_platform(p), p))
        .collect();
    for kit in built_in_kits() {
        for platform in platforms {
            themes.push((kit.name.clone(), kit.build_for(platform), platform));
        }
    }
    let mut failures = Vec::new();
    for (name, theme, platform) in &themes {
        for appearance in [Appearance::Light, Appearance::Dark] {
            for (high, system) in contrast_models(*platform) {
                let high = high && (system || !theme.high_contrast_follows_os());
                let rgba = |color: Color| match theme.resolve_with(color, appearance, high) {
                    ColorValue::Rgba(c) => c,
                    ColorValue::System(s) => {
                        reference_system_color(*platform, s, appearance, system)
                    }
                };
                let window = composite(
                    rgba(T::WindowBackground.into()),
                    match appearance {
                        Appearance::Dark => Rgba::rgb(0, 0, 0),
                        _ => Rgba::rgb(255, 255, 255),
                    },
                );
                for surface in [
                    T::WindowBackground,
                    T::GroupBackground,
                    T::ElevatedBackground,
                ] {
                    let card = composite(rgba(surface.into()), window);
                    let mut check = |what: &str, over: Color, under: Rgba, min: f64| {
                        let ratio = contrast_ratio(composite(rgba(over), under), under);
                        if ratio + 1e-3 < min {
                            failures.push(format!(
                                "{name} on {platform:?} {appearance:?} high {high}, system \
                                 {system}: {what} on {surface:?} is {ratio:.2}:1"
                            ));
                        }
                    };
                    let day = theme.components.calendar_day;
                    for (what, state) in [
                        ("a day", ControlState::Rest),
                        ("a hovered day", ControlState::Hover),
                        ("a pressed day", ControlState::Pressed),
                        ("the chosen day", ControlState::Selected),
                    ] {
                        let style = day.resolve(state);
                        let fill = style
                            .background
                            .map_or(card, |fill| composite(rgba(fill), card));
                        let text = style.foreground.expect("a day has a text colour");
                        check(what, text, fill, 4.5);
                    }
                    check("the focus ring", T::FocusRing.into(), card, 3.0);
                    // The chosen day stands out from the card, by its
                    // outline or its fill. Its focus ring, in its text's
                    // colour, stands out from the outline it replaces.
                    let chosen = day.resolve(ControlState::Selected);
                    let outline = chosen.border.expect("the chosen day is outlined");
                    let fill = composite(rgba(chosen.background.unwrap()), card);
                    if contrast_ratio(fill, card) < 3.0 {
                        check("the chosen day's outline", outline, card, 3.0);
                    }
                    let ring = chosen.foreground.unwrap();
                    let outline = composite(rgba(outline), card);
                    // A two-tone ring has a line inside the outline.
                    match theme.metrics.focus_ring_style {
                        FocusRingStyle::TwoTone => check("the ring's inner line", ring, fill, 3.0),
                        _ => check("the chosen day's focus ring", ring, outline, 3.0),
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A table's header (`table_header`, W6-C) reads at rest, hovered,
/// pressed and on the sorted column, in every preset and built-in kit on
/// every platform, light and dark at every contrast, on every surface a
/// table sits on. A platform's own preset is exempt where the platform
/// draws its own header (`sends_table_look`): the style is not drawn there.
#[test]
fn a_table_header_reads_in_every_state_of_every_theme() {
    use super::contrast::{contrast_models, reference_system_color};
    use crate::theme::ControlState;
    let platforms = [Platform::MacOS, Platform::Windows, Platform::Linux];
    let mut themes: Vec<(String, Theme, Platform)> = platforms
        .into_iter()
        .map(|p| ("preset".to_owned(), Theme::for_platform(p), p))
        .collect();
    for kit in built_in_kits() {
        for platform in platforms {
            themes.push((kit.name.clone(), kit.build_for(platform), platform));
        }
    }
    let mut failures = Vec::new();
    for (name, theme, platform) in &themes {
        if !crate::theme::sends_table_look(theme, *platform) {
            continue;
        }
        for appearance in [Appearance::Light, Appearance::Dark] {
            for (high, system) in contrast_models(*platform) {
                let high = high && (system || !theme.high_contrast_follows_os());
                let rgba = |color: Color| match theme.resolve_with(color, appearance, high) {
                    ColorValue::Rgba(c) => c,
                    ColorValue::System(s) => {
                        reference_system_color(*platform, s, appearance, system)
                    }
                };
                let window = composite(
                    rgba(T::WindowBackground.into()),
                    match appearance {
                        Appearance::Dark => Rgba::rgb(0, 0, 0),
                        _ => Rgba::rgb(255, 255, 255),
                    },
                );
                for surface in [
                    T::WindowBackground,
                    T::GroupBackground,
                    T::ElevatedBackground,
                ] {
                    let under = composite(rgba(surface.into()), window);
                    let header = theme.components.table_header;
                    let rest = header.resolve(ControlState::Rest);
                    let base = rest
                        .background
                        .map_or(under, |fill| composite(rgba(fill), under));
                    for (what, state) in [
                        ("a header", ControlState::Rest),
                        ("a hovered header", ControlState::Hover),
                        ("a pressed header", ControlState::Pressed),
                        ("the sorted column's header", ControlState::Selected),
                    ] {
                        let style = header.resolve(state);
                        let fill = match state {
                            ControlState::Rest => base,
                            _ => style.background.map_or(base, |f| composite(rgba(f), base)),
                        };
                        let text = style.foreground.expect("a header has a text colour");
                        let ratio = contrast_ratio(composite(rgba(text), fill), fill);
                        if ratio + 1e-3 < 4.5 {
                            failures.push(format!(
                                "{name} on {platform:?} {appearance:?} high {high}, system \
                                 {system}: {what} on {surface:?} is {ratio:.2}:1"
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
