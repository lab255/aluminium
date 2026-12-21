//! `DesignKit::build`: parameters → reference ramps → semantic tokens.

use super::color_space::{
    composite, contrast_ratio, ensure_contrast, to_oklch, to_rgba, with_alpha, Oklch,
};
use super::{Accent, DesignKit, ElevationStyle, KitWarning, RadiusStyle};
use crate::protocol::{Rgba, SystemColor};
use crate::theme::presets;
use crate::theme::tokens::{
    Easing, ElevationLevel, Elevations, Motion, Radii, Shadow, Spacing, Strokes, ThemeMetrics,
};
use crate::theme::typography::{FontSlots, FontWeight, TypeScale, TypeStyle};
use crate::theme::{
    Color, ColorToken, Components, ControlStyle, Idiom, LayoutMetrics, Palette, PaletteOverrides,
    Platform, StateStyle, Theme, WidthRange,
};
use std::borrow::Cow;
use std::time::Duration;

/// The kit's parameters after clamping, as the build uses them.
struct Params {
    neutral_hue: f64,
    neutral_chroma: f64,
    neutral_contrast: f64,
    radius_base: f32,
    density: f32,
    type_base: f32,
    type_ratio: f32,
    control_height: f32,
    stroke_width: f32,
    stroke_contrast: f64,
    motion_speed: f32,
    easing: Easing,
    focus_width: f32,
    focus_offset: f32,
}

/// Clamp `value` into `lo..=hi` (a non-finite value becomes `default`),
/// noting a warning when it changed.
fn clamp(
    warnings: &mut Vec<KitWarning>,
    name: &'static str,
    value: f32,
    lo: f32,
    hi: f32,
    default: f32,
) -> f32 {
    let used = if value.is_finite() {
        value.clamp(lo, hi)
    } else {
        default
    };
    if used != value {
        warnings.push(KitWarning::Parameter { name, value, used });
    }
    used
}

fn params(kit: &DesignKit) -> (Params, Vec<KitWarning>) {
    let mut w = Vec::new();
    let hue = if kit.neutral.hue.is_finite() {
        kit.neutral.hue
    } else {
        w.push(KitWarning::Parameter {
            name: "neutral.hue",
            value: kit.neutral.hue,
            used: 0.0,
        });
        0.0
    };
    let density = match kit.density {
        super::Density::Factor(f) => clamp(&mut w, "density", f, 0.5, 2.0, 1.0),
        d => d.factor(),
    };
    let easing = match kit.motion.easing {
        Easing::CubicBezier(a, b, c, d) if ![a, b, c, d].iter().all(|v| v.is_finite()) => {
            w.push(KitWarning::Parameter {
                name: "motion.easing",
                value: f32::NAN,
                used: 0.0,
            });
            super::MotionStyle::default().easing
        }
        e => e,
    };
    for (name, weight) in [
        ("type_scale.regular", kit.type_scale.regular),
        ("type_scale.emphasis", kit.type_scale.emphasis),
    ] {
        let used = weight.0.clamp(1, 1000);
        if used != weight.0 {
            w.push(KitWarning::Parameter {
                name,
                value: f32::from(weight.0),
                used: f32::from(used),
            });
        }
    }
    let p = Params {
        neutral_hue: f64::from(hue),
        neutral_chroma: f64::from(clamp(
            &mut w,
            "neutral.chroma",
            kit.neutral.chroma,
            0.0,
            0.08,
            0.0,
        )),
        neutral_contrast: f64::from(clamp(
            &mut w,
            "neutral.contrast",
            kit.neutral.contrast,
            0.0,
            1.0,
            0.5,
        )),
        radius_base: clamp(&mut w, "radius.base", kit.radius.base, 0.0, 48.0, 6.0),
        density,
        type_base: clamp(
            &mut w,
            "type_scale.base",
            kit.type_scale.base,
            8.0,
            32.0,
            13.0,
        ),
        type_ratio: clamp(
            &mut w,
            "type_scale.ratio",
            kit.type_scale.ratio,
            1.0,
            2.0,
            1.2,
        ),
        control_height: clamp(
            &mut w,
            "control_height",
            kit.control_height,
            16.0,
            64.0,
            28.0,
        ),
        stroke_width: clamp(&mut w, "stroke.width", kit.stroke.width, 0.5, 4.0, 1.0),
        stroke_contrast: f64::from(clamp(
            &mut w,
            "stroke.contrast",
            kit.stroke.contrast,
            0.0,
            1.0,
            0.5,
        )),
        motion_speed: clamp(&mut w, "motion.speed", kit.motion.speed, 0.25, 4.0, 1.0),
        easing,
        focus_width: clamp(
            &mut w,
            "focus_ring.width",
            kit.focus_ring.width,
            1.0,
            6.0,
            2.0,
        ),
        focus_offset: clamp(
            &mut w,
            "focus_ring.offset",
            kit.focus_ring.offset,
            -4.0,
            6.0,
            2.0,
        ),
    };
    (p, w)
}

pub(super) fn parameter_warnings(kit: &DesignKit) -> Vec<KitWarning> {
    params(kit).1
}

/// A warning when the built theme's regular control is shorter than
/// `platform`'s minimum hit target (`DESIGN_SYSTEM.md` §4.2).
pub(super) fn hit_target_warning(theme: &Theme, platform: Platform) -> Option<KitWarning> {
    let minimum = LayoutMetrics::for_platform(platform).min_hit_target;
    let control_height = theme.metrics.control_height_regular;
    (control_height < minimum).then_some(KitWarning::HitTarget {
        platform,
        control_height,
        minimum,
    })
}

pub(super) fn build(kit: &DesignKit, platform: Platform) -> Theme {
    let (mut p, _) = params(kit);
    let min_hit_target = LayoutMetrics::for_platform(platform).min_hit_target;
    if kit.fit_hit_target && p.control_height * p.density < min_hit_target {
        p.control_height = min_hit_target / p.density;
    }
    let (colors, high_contrast, destructive) = palette(kit, &p, platform);
    // Boxed as it is built (#119), then given the kit's destructive fill.
    let mut components = crate::theme::Components::boxed(components);
    components.button.destructive = destructive;
    Theme {
        name: Cow::Owned(kit.name.clone()),
        colors,
        type_scale: type_scale(kit, &p),
        metrics: metrics(kit, &p),
        motion: motion(&p),
        components,
        control_style: ControlStyle::Themed,
        layout: layout(&p, min_hit_target),
        // A kit changes appearance, not behaviour (DESIGN_SYSTEM.md §2.4).
        idiom: Idiom::for_platform(platform),
        elevation: elevation(kit, &p),
        contrast: kit.contrast,
        high_contrast,
        // A kit never claims a platform's native contrast exceptions.
        native_palette: None,
        // WAVE4B §2.6 trait 1: a kit owns its window, painting it and the
        // title bar with its own window colour.
        window_background: Some(Color::Token(ColorToken::WindowBackground)),
    }
}

/// The shared component table, with a kit's tracks: the empty part of a
/// slider, a progress bar and a switch that is off. The table fills them
/// with the pressed wash, which a kit keeps weak enough to read text on; a
/// track has no text and must show, so it takes the separator's ink, which
/// also strengthens at high contrast.
fn components() -> Components {
    let mut c = presets::components();
    for track in [&mut c.slider, &mut c.progress, &mut c.switch] {
        track.rest.background = Some(ColorToken::Separator.into());
    }
    c
}

// ---------------------------------------------------------------------------
// Colour

const WHITE: Rgba = Rgba::rgb(255, 255, 255);

/// The default seeds for the status colours (OKLCH), when the kit gives
/// none: red, amber, green, blue.
const DANGER: Oklch = Oklch {
    l: 0.58,
    c: 0.20,
    h: 27.0,
};
const WARNING: Oklch = Oklch {
    l: 0.72,
    c: 0.16,
    h: 70.0,
};
const SUCCESS: Oklch = Oklch {
    l: 0.60,
    c: 0.15,
    h: 150.0,
};
const INFO: Oklch = Oklch {
    l: 0.58,
    c: 0.15,
    h: 250.0,
};

/// One appearance's neutral ramp: `t` runs from the background end (0) to
/// the foreground end (1). Light runs L 1 → 0.22, dark mirrors it
/// L 0.16 → 0.98. Chroma peaks mid-ramp and is zero at both ends, so white
/// stays white and the tint shows in the greys between.
#[derive(Clone, Copy)]
struct Ramp {
    dark: bool,
    hue: f64,
    chroma: f64,
}

impl Ramp {
    fn oklch(self, t: f64) -> Oklch {
        let t = t.clamp(0.0, 1.0);
        let l = if self.dark {
            0.16 + 0.82 * t
        } else {
            1.0 - 0.78 * t
        };
        let taper = 1.0 - (2.0 * t - 1.0).powi(2);
        Oklch::new(l, self.chroma * taper, self.hue)
    }

    fn at(self, t: f64) -> Rgba {
        to_rgba(self.oklch(t))
    }

    /// The foreground end at `alpha`: a translucent ink for separators and
    /// state fills.
    fn ink(self, alpha: f64) -> Rgba {
        with_alpha(self.at(1.0), alpha)
    }
}

/// The colour along `seed` that contrasts by `min` with every background in
/// `against` (all on the same side of it, so each step only moves further
/// away).
fn passing(seed: Oklch, against: &[Rgba], min: f64) -> Rgba {
    let mut color = to_rgba(seed);
    for &bg in against {
        color = ensure_contrast(to_oklch(color).with_c(seed.c), bg, min);
    }
    color
}

/// The status seed: the kit's colour or the default hue.
fn status_seed(seed: Option<Rgba>, default: Oklch) -> Oklch {
    seed.map(to_oklch).unwrap_or(default)
}

/// An accent and the text on it. Light: the accent darkens until white
/// reaches 4.5:1 (unless near-black already does). Dark: the accent stays
/// if white reaches 4.5:1, else it lightens until near-black does. Either
/// way the accent first contrasts 3:1 with the window.
fn accent_pair(seed: Oklch, window: Rgba, ink: Rgba, dark: bool) -> (Rgba, Rgba) {
    let seed = if dark {
        seed.with_l(seed.l.max(0.62))
    } else {
        seed.with_l(seed.l.clamp(0.35, 0.72))
    };
    let accent = ensure_contrast(seed, window, 3.0);
    let ok = |a: Rgba, on: Rgba| contrast_ratio(on, a) >= 4.5;
    let accent_oklch = to_oklch(accent).with_c(seed.c);
    if dark {
        if ok(accent, WHITE) {
            (accent, WHITE)
        } else {
            (ensure_contrast(accent_oklch, ink, 4.5), ink)
        }
    } else if ok(accent, ink) && !ok(accent, WHITE) {
        (accent, ink)
    } else {
        (ensure_contrast(accent_oklch, WHITE, 4.5), WHITE)
    }
}

/// `token`'s position in [`ColorToken::ALL`].
fn token_index(token: ColorToken) -> usize {
    ColorToken::ALL
        .iter()
        .position(|&t| t == token)
        .expect("every token is in ColorToken::ALL")
}

/// One appearance's colours at one contrast, by [`token_index`].
#[derive(Clone)]
struct Colors([Rgba; ColorToken::ALL.len()]);

impl Colors {
    fn get(&self, token: ColorToken) -> Rgba {
        self.0[token_index(token)]
    }

    fn set(&mut self, token: ColorToken, color: Rgba) {
        self.0[token_index(token)] = color;
    }
}

/// Every colour one appearance needs, standard and high contrast.
struct Side {
    std: Colors,
    high: Colors,
    /// The danger colour before it is solved as text, and the text on it: a
    /// destructive prominent button's fill and label.
    danger_fill: (Rgba, Rgba),
}

/// The strength of the hover and pressed washes, as the ink's alpha. The
/// same at high contrast: a stronger wash would spend the contrast the
/// person asked for.
const fn wash(dark: bool) -> (f64, f64) {
    if dark {
        (0.06, 0.10)
    } else {
        (0.05, 0.08)
    }
}

/// The strength of the web's trough at high contrast in light appearance, as
/// the label's alpha.
const HIGH_TROUGH: f64 = 0.20;

/// `color` moved along its lightness until it reaches `min` on every
/// background. Each step answers the worst background, so a colour that
/// already passes stays exactly as it is.
pub(crate) fn readable(color: Rgba, backgrounds: &[Rgba], min: f64) -> Rgba {
    let mut out = color;
    for _ in 0..4 {
        let mut worst = (f64::INFINITY, out);
        for &bg in backgrounds {
            let ratio = contrast_ratio(out, bg);
            if ratio < worst.0 {
                worst = (ratio, bg);
            }
        }
        if worst.0 >= min {
            break;
        }
        out = ensure_contrast(to_oklch(out), worst.1, min);
    }
    out
}

/// The surfaces the kit's floating levels are filled with: a tinted kit's
/// are lighter than any named background.
fn raised_surfaces(kit: &DesignKit, p: &Params, colors: &Colors, dark: bool) -> Vec<Rgba> {
    let e = elevation(kit, p);
    [e.raised, e.overlay, e.dialog]
        .iter()
        .filter_map(|level| match level.background? {
            Color::Token(token) => Some(colors.get(token)),
            Color::Adaptive {
                light,
                dark: dark_fill,
            } => Some(if dark { dark_fill } else { light }),
            Color::Rgba(fill) => Some(fill),
            Color::System(_) => None,
        })
        .collect()
}

/// Solve the text colours again for the states a person can put them in.
///
/// A hovered, pressed or selected part draws a wash over its surface, and
/// text has to read on that too: 4.5:1, or 7:1 at high contrast, where a
/// solid accent also gives its label 7:1. `raised` is the fills of the
/// kit's floating levels.
///
/// The web design system solves the same way; keep the two in step.
fn solve_states(c: &mut Colors, raised: &[Rgba], dark: bool, high: bool) {
    use ColorToken as T;
    let text_min = if high { 7.0 } else { 4.5 };
    // A little headroom, for rounding in a compositor's own blending.
    let aim = text_min + 0.1;
    let (hover, pressed) = (c.get(T::FillHover), c.get(T::FillPressed));
    // Each background at rest, hovered and pressed.
    let states = |backgrounds: &[Rgba]| -> Vec<Rgba> {
        backgrounds
            .iter()
            .flat_map(|&bg| [bg, composite(hover, bg), composite(pressed, bg)])
            .collect()
    };

    // Every surface of a kit is opaque, so one nested in another is itself.
    let window = c.get(T::WindowBackground);
    let mut surfaces = vec![
        window,
        c.get(T::ControlBackground),
        c.get(T::ElevatedBackground),
        c.get(T::GroupBackground),
        c.get(T::SidebarBackground),
    ];
    surfaces.extend_from_slice(raised);
    let everywhere = states(&surfaces);

    // Solid fills reach 4.5:1 under their label already. High contrast
    // asks for 7:1: the fill gives way and the label stays, unless the fill
    // then fades into the window (a light accent under a dark label, in
    // light appearance). It is also a checkbox's and a slider's fill, which
    // must stand out at 3:1, so there the label turns white instead.
    if high {
        let mut label = c.get(T::OnAccent);
        let mut accent = readable(c.get(T::Accent), &[label], aim);
        if contrast_ratio(accent, window) < 3.0 {
            label = WHITE;
            accent = readable(c.get(T::Accent), &[label], aim);
        }
        for (fill, text) in [
            (T::Accent, T::OnAccent),
            (T::SelectedBackground, T::SelectedLabel),
        ] {
            c.set(fill, accent);
            c.set(text, label);
        }
    }

    // Secondary text also sits on an accent tint (a soft selection). The
    // tint weakens before that text moves far: a pale accent on a dark page
    // would otherwise wash the text out. `tint` is in hundredths.
    // At high contrast it is also solved on a segmented control's trough,
    // whose unselected labels the web sets in it in light appearance only.
    let accent = c.get(T::Accent);
    let mut under_secondary = everywhere.clone();
    if high && !dark {
        let trough = with_alpha(c.get(T::Label), HIGH_TROUGH);
        under_secondary.extend(surfaces.iter().map(|&bg| composite(trough, bg)));
    }
    let secondary = readable(c.get(T::SecondaryLabel), &under_secondary, aim);
    let on_tint = |tint: u32| {
        let fill = with_alpha(accent, f64::from(tint) / 100.0);
        let tinted: Vec<Rgba> = surfaces.iter().map(|&bg| composite(fill, bg)).collect();
        readable(secondary, &states(&tinted), aim)
    };
    let mut tint = if dark { 16 } else { 12 };
    while tint > 6 && (to_oklch(on_tint(tint)).l - to_oklch(secondary).l).abs() > 0.04 {
        tint -= 1;
    }
    c.set(T::SecondaryLabel, on_tint(tint));

    for token in [T::AccentText, T::Link] {
        c.set(token, readable(c.get(token), &everywhere, aim));
    }

    // A status colour is text (an error message, a destructive button), so
    // it reads on every surface and on its own tint.
    for (token, background) in [
        (T::Danger, T::DangerBackground),
        (T::Warning, T::WarningBackground),
        (T::Success, T::SuccessBackground),
        (T::Info, T::InfoBackground),
    ] {
        let mut backgrounds = everywhere.clone();
        backgrounds.extend(states(&[c.get(background)]));
        c.set(token, readable(c.get(token), &backgrounds, aim));
    }
}

fn side(kit: &DesignKit, p: &Params, dark: bool) -> Side {
    use ColorToken as T;
    let n = Ramp {
        dark,
        hue: p.neutral_hue,
        chroma: p.neutral_chroma,
    };
    let k = p.neutral_contrast;
    let s = p.stroke_contrast;
    let mut std = Colors([Rgba::rgb(0, 0, 0); ColorToken::ALL.len()]);
    let mut set = |token: T, color: Rgba| std.set(token, color);

    // Backgrounds.
    let (window, control, elevated, group, sidebar) = if dark {
        (
            n.at(0.03 - 0.02 * k),
            n.at(0.07),
            n.at(0.12),
            n.at(0.07),
            n.at(0.0),
        )
    } else {
        (
            n.at(0.015 + 0.025 * k),
            n.at(0.0),
            n.at(0.0),
            n.at(0.0),
            n.at(0.05 + 0.03 * k),
        )
    };
    let status_bg = |seed: Oklch| {
        if dark {
            to_rgba(Oklch::new(0.30, seed.c.min(0.06), seed.h))
        } else {
            to_rgba(Oklch::new(0.95, seed.c.min(0.04), seed.h))
        }
    };
    let danger_seed = status_seed(kit.status.danger, DANGER);
    let warning_seed = status_seed(kit.status.warning, WARNING);
    let success_seed = status_seed(kit.status.success, SUCCESS);
    let info_seed = status_seed(kit.status.info, INFO);
    let status_bgs = [
        status_bg(danger_seed),
        status_bg(warning_seed),
        status_bg(success_seed),
        status_bg(info_seed),
    ];
    let mut text_bgs = vec![window, control, elevated, group, sidebar];
    text_bgs.extend(status_bgs);
    let content_bgs = [window, control, elevated, group];
    // Every background a label can sit on: content and the sidebar.
    let label_bgs = [window, control, elevated, group, sidebar];

    // Labels: each is pushed away from every background it is checked on,
    // aiming above the minimum. Every label is body text, so even the
    // tertiary one (and placeholders) reaches 4.5:1 on all of them; it stays
    // below the secondary label by starting from a weaker seed. 4.6, not
    // 4.5: 8-bit rounding can land just under the target.
    let label = passing(n.oklch(1.0), &text_bgs, 7.0);
    let secondary = passing(n.oklch(0.62 + 0.15 * k), &label_bgs, 4.6);
    let tertiary = passing(n.oklch(0.45 + 0.10 * k), &label_bgs, 4.6);
    let strong_border = passing(n.oklch(0.50), &[control, window], 3.0);
    let ink = if dark { n.at(0.0) } else { n.at(1.0) };

    set(T::Label, label);
    set(T::SecondaryLabel, secondary);
    set(T::TertiaryLabel, tertiary);
    set(T::Placeholder, tertiary);
    set(T::WindowBackground, window);
    set(T::ControlBackground, control);
    set(T::ElevatedBackground, elevated);
    set(T::GroupBackground, group);
    set(T::SidebarBackground, sidebar);
    let (hover, pressed) = wash(dark);
    let disabled = if dark { 0.05 } else { 0.04 };
    set(T::FillHover, n.ink(hover));
    set(T::FillPressed, n.ink(pressed));
    set(T::FillDisabled, n.ink(disabled));
    set(T::Separator, n.ink(0.08 + 0.12 * s));
    set(T::Border, n.ink(0.12 + 0.16 * s));
    set(T::StrongBorder, strong_border);
    set(
        T::Scrim,
        with_alpha(Rgba::rgb(0, 0, 0), if dark { 0.55 } else { 0.35 }),
    );

    // Accent.
    let accent_seed = match kit.accent {
        Accent::Seed(seed) => to_oklch(seed),
        Accent::System => to_oklch(Rgba::rgb(0, 122, 255)),
    };
    let (accent, on_accent) = accent_pair(accent_seed, window, ink, dark);
    set(T::Accent, accent);
    set(T::OnAccent, on_accent);
    set(T::SelectedBackground, accent);
    set(T::SelectedLabel, on_accent);
    // 4.6, not 4.5: the accent's chroma keeps 8-bit rounding from landing
    // exactly on the target, so aim a little above it.
    set(T::Link, passing(accent_seed, &label_bgs, 4.6));
    // The accent as text (WAVE4B §2.2): the seed moved to 4.5:1 against
    // every background accent text sits on, the way `Link` is.
    set(T::AccentText, passing(accent_seed, &label_bgs, 4.6));
    // The hairline around a group is the kit's separator.
    set(T::GroupBorder, n.ink(0.08 + 0.12 * s));
    let focus_seed = kit.focus_ring.color.map(to_oklch).unwrap_or(accent_seed);
    let focus = passing(focus_seed, &[window, control, elevated, sidebar], 3.0);
    set(T::FocusRing, focus);

    // Status: readable as text (4.5:1) on every content background;
    // `solve_states` adds the sidebar, the tints and the washes.
    let status = |seed: Oklch| {
        let seed = if dark {
            seed.with_l(seed.l.max(0.72))
        } else {
            seed
        };
        passing(seed, &content_bgs, 4.5)
    };
    set(T::Danger, status(danger_seed));
    set(T::Warning, status(warning_seed));
    set(T::Success, status(success_seed));
    set(T::Info, status(info_seed));
    set(T::DangerBackground, status_bgs[0]);
    set(T::WarningBackground, status_bgs[1]);
    set(T::SuccessBackground, status_bgs[2]);
    set(T::InfoBackground, status_bgs[3]);

    // High contrast: stronger labels and strokes.
    let mut high = std.clone();
    for (token, color) in [
        // Past the ramp's end: black or white, keeping the tint.
        (
            T::Label,
            passing(
                n.oklch(1.0).with_l(if dark { 1.0 } else { 0.08 }),
                &text_bgs,
                12.0,
            ),
        ),
        (T::SecondaryLabel, passing(n.oklch(0.85), &label_bgs, 7.0)),
        (T::TertiaryLabel, passing(n.oklch(0.70), &label_bgs, 4.6)),
        (T::Placeholder, passing(n.oklch(0.70), &label_bgs, 4.6)),
        (T::Separator, n.ink(0.35 + 0.15 * s)),
        (T::GroupBorder, n.ink(0.35 + 0.15 * s)),
        (T::Border, n.ink(0.45 + 0.15 * s)),
        (
            T::StrongBorder,
            passing(n.oklch(0.75), &[control, window], 4.5),
        ),
        (T::Link, passing(accent_seed, &label_bgs, 7.0)),
        (T::AccentText, passing(accent_seed, &label_bgs, 7.0)),
        (
            T::FocusRing,
            passing(focus_seed, &[window, control, elevated, sidebar], 4.5),
        ),
    ] {
        high.set(token, color);
    }

    // Against white or the dark surfaces, `status` has already given the
    // fill 4.5:1, so one of the accent's two label colours reads on it.
    let danger_fill = (std.get(T::Danger), if dark { ink } else { WHITE });

    let raised = raised_surfaces(kit, p, &std, dark);
    solve_states(&mut std, &raised, dark, false);
    solve_states(&mut high, &raised, dark, true);
    Side {
        std,
        high,
        danger_fill,
    }
}

/// The palette, its high-contrast overrides, and a destructive prominent
/// button's fill and text.
fn palette(
    kit: &DesignKit,
    p: &Params,
    platform: Platform,
) -> (Palette, PaletteOverrides, StateStyle) {
    let light = side(kit, p, false);
    let dark = side(kit, p, true);
    let mut palette = presets::macos_palette();
    for token in ColorToken::ALL {
        palette.set(
            token,
            Color::adaptive(light.std.get(token), dark.std.get(token)),
        );
    }
    if kit.accent == Accent::System {
        palette.set(ColorToken::Accent, SystemColor::Accent);
        // White on the accent, as AppKit and libadwaita draw it; on
        // Windows the backend's text on its accent fill, which is black on
        // the dark theme's light accent shade (R5-W17).
        let (on_accent, on_selection): (Color, Color) = match platform {
            Platform::Windows => (
                SystemColor::TextOnAccent.into(),
                SystemColor::SelectedContentText.into(),
            ),
            _ => (WHITE.into(), WHITE.into()),
        };
        palette.set(ColorToken::OnAccent, on_accent);
        palette.set(ColorToken::Link, SystemColor::Link);
        // The platform preset's mapping of accent text (WAVE4B §2.2):
        // AppKit draws it with the accent itself; Windows and GNOME have a
        // separate accent-text colour, which their backends report as the
        // link colour.
        palette.set(
            ColorToken::AccentText,
            match platform {
                Platform::MacOS => SystemColor::Accent,
                _ => SystemColor::Link,
            },
        );
        palette.set(
            ColorToken::SelectedBackground,
            SystemColor::SelectedContentBackground,
        );
        palette.set(ColorToken::SelectedLabel, on_selection);
        if kit.focus_ring.color.is_none() {
            palette.set(ColorToken::FocusRing, SystemColor::Accent);
        }
    }
    let mut high = PaletteOverrides::new();
    for token in ColorToken::ALL {
        // The platform decides a system colour at every contrast, and so
        // the text on it.
        let platforms = matches!(palette.get(token), Color::System(_))
            || (kit.accent == Accent::System
                && matches!(token, ColorToken::OnAccent | ColorToken::SelectedLabel));
        let color = Color::adaptive(light.high.get(token), dark.high.get(token));
        if !platforms && palette.get(token) != color {
            high.set(token, color);
        }
    }
    let (light_fill, light_text) = light.danger_fill;
    let (dark_fill, dark_text) = dark.danger_fill;
    let destructive = StateStyle::default()
        .background(Color::adaptive(light_fill, dark_fill))
        .foreground(Color::adaptive(light_text, dark_text));
    (palette, high, destructive)
}

// ---------------------------------------------------------------------------
// Type, metrics, layout, motion, elevation

fn type_scale(kit: &DesignKit, p: &Params) -> TypeScale {
    let ramp = &kit.type_scale;
    let (b, r) = (p.type_base, p.type_ratio);
    let weight = |w: FontWeight| FontWeight(w.0.clamp(1, 1000));
    let (regular, emphasis) = (weight(ramp.regular), weight(ramp.emphasis));
    let style = |size: f32, w: FontWeight| {
        let size = size.round().max(1.0);
        let line = size + (size * 0.4).clamp(3.0, 6.0).round();
        TypeStyle::new(size, w, line).with_family(ramp.family)
    };
    TypeScale {
        large_title: style(b * r.powi(4), emphasis),
        title1: style(b * r.powi(3), emphasis),
        title2: style(b * r.powi(2), emphasis),
        title3: style(b * r, emphasis),
        headline: style(b, emphasis),
        body: style(b, regular),
        callout: style(b / r.sqrt(), regular),
        footnote: style(b / r, regular),
        caption: style(b / r.powf(1.5), regular),
        relative_to_platform_body: ramp.relative_to_platform_body,
        fonts: FontSlots::SYSTEM,
    }
}

/// `v` rounded to whole points, at least 1 when `v` is positive.
fn pt(v: f32) -> f32 {
    if v > 0.0 {
        v.round().max(1.0)
    } else {
        0.0
    }
}

/// `v` rounded to half points.
fn half(v: f32) -> f32 {
    (v * 2.0).round() / 2.0
}

const FULL: f32 = 999.0;

fn metrics(kit: &DesignKit, p: &Params) -> ThemeMetrics {
    let f = p.density;
    let b = p.radius_base;
    let radius = match kit.radius.style {
        RadiusStyle::Sharp => Radii {
            small: 0.0,
            medium: 0.0,
            large: 0.0,
            xl: 0.0,
            full: FULL,
        },
        RadiusStyle::Rounded => Radii {
            small: half(b / 2.0),
            medium: half(b),
            large: half(b * 2.0),
            xl: half(b * 3.0),
            full: FULL,
        },
        RadiusStyle::Pill => Radii {
            small: half(b / 2.0),
            medium: FULL,
            large: half(b * 2.0),
            xl: half(b * 3.0),
            full: FULL,
        },
    };
    let h = p.control_height * f;
    ThemeMetrics {
        spacing: Spacing {
            xxs: pt(2.0 * f),
            xs: pt(4.0 * f),
            sm: pt(8.0 * f),
            md: pt(12.0 * f),
            lg: pt(16.0 * f),
            xl: pt(24.0 * f),
            xxl: pt(32.0 * f),
        },
        radius,
        border_width: p.stroke_width,
        stroke: Strokes {
            hairline: p.stroke_width,
            regular: p.stroke_width,
            strong: p.stroke_width * 2.0,
        },
        control_height_small: pt(h * 0.8),
        control_height_regular: pt(h),
        control_height_large: pt(h * 1.2),
        focus_ring_width: p.focus_width,
        focus_ring_offset: p.focus_offset,
        focus_ring_style: kit.focus_ring.style,
        radius_group: radius_group(kit.radius.style, b),
    }
}

/// A group's radius (WAVE4B §2.6 trait 2): one and a half times the base
/// radius, to the half point, so a control and its container never share
/// a radius; none when the kit is sharp. A pill kit's controls are fully
/// rounded, and its groups take the same rule from the base radius.
pub(super) fn radius_group(style: RadiusStyle, base: f32) -> f32 {
    match style {
        RadiusStyle::Sharp => 0.0,
        RadiusStyle::Rounded | RadiusStyle::Pill => half(base * 1.5),
    }
}

/// The kit's layout table (WAVE4B §2.6 trait 3): a strict 4pt grid at
/// regular density, every value scaled by density and rounded to whole
/// points.
fn layout(p: &Params, min_hit_target: f32) -> LayoutMetrics {
    let f = p.density;
    let mut layout = LayoutMetrics::macos();
    layout.window_margin = pt(24.0 * f);
    layout.window_margin_block = pt(24.0 * f);
    layout.control = pt(8.0 * f);
    layout.related = pt(4.0 * f);
    layout.group = pt(24.0 * f);
    layout.section_header = pt(8.0 * f);
    layout.button = pt(8.0 * f);
    layout.row_inset_horizontal = pt(12.0 * f);
    layout.row_inset_vertical = pt(8.0 * f);
    layout.row_height_small = pt(32.0 * f);
    layout.row_height_regular = pt(36.0 * f);
    layout.row_height_large = pt(44.0 * f);
    layout.form_row_min_height = pt(44.0 * f);
    layout.sidebar_row_height = pt(32.0 * f);
    layout.row_gap = 0.0;
    layout.row_icon_size = pt(16.0 * f);
    layout.content_max_width = Some(720.0);
    layout.sidebar_width = WidthRange::new(180.0, 240.0, 320.0);
    // The platform's minimum, not the kit's own smallest control: a check
    // against it must catch an undersized kit (see `hit_target_warning`).
    layout.min_hit_target = min_hit_target;
    layout
}

fn motion(p: &Params) -> Motion {
    let ms = |base: f32| Duration::from_millis((base / p.motion_speed).round() as u64);
    Motion {
        short: ms(100.0),
        medium: ms(200.0),
        long: ms(350.0),
        easing: p.easing,
    }
}

fn elevation(kit: &DesignKit, p: &Params) -> Elevations {
    let elevated = Some(Color::Token(ColorToken::ElevatedBackground));
    let level = |shadow, background| ElevationLevel::new(shadow, background);
    match kit.elevation {
        ElevationStyle::Shadow => {
            let shadow = |light: u8, dark: u8, y: f32, blur: f32| {
                Some(Shadow::new(
                    Color::adaptive(Rgba::new(0, 0, 0, light), Rgba::new(0, 0, 0, dark)),
                    0.0,
                    y,
                    blur,
                ))
            };
            Elevations {
                raised: level(shadow(26, 77, 1.0, 2.0), elevated),
                overlay: level(shadow(41, 102, 4.0, 16.0), elevated),
                dialog: level(shadow(61, 128, 16.0, 40.0), elevated),
                drag: level(shadow(51, 115, 8.0, 24.0), elevated),
            }
        }
        ElevationStyle::Flat => Elevations {
            raised: level(None, elevated),
            overlay: level(None, elevated),
            dialog: level(None, elevated),
            drag: level(None, elevated),
        },
        ElevationStyle::Tinted => {
            let n = |dark| Ramp {
                dark,
                hue: p.neutral_hue,
                chroma: p.neutral_chroma,
            };
            // Light: each level whiter than the window; dark: each lighter.
            let tint = |light_t: f64, dark_t: f64| {
                Some(Color::adaptive(n(false).at(light_t), n(true).at(dark_t)))
            };
            Elevations {
                raised: level(None, tint(0.0, 0.08)),
                overlay: level(None, tint(0.0, 0.12)),
                dialog: level(None, tint(0.0, 0.16)),
                drag: level(None, tint(0.0, 0.20)),
            }
        }
    }
}
