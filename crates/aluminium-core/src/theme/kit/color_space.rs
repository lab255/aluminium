//! Colour arithmetic for the design kit: sRGB ↔ OKLab/OKLCH (Björn
//! Ottosson's perceptual space, so ramp steps look even), gamut mapping by
//! chroma reduction, alpha compositing and WCAG 2 contrast.
//!
//! Every function is total: non-finite input is treated as 0, and results
//! are clamped into range, so the kit can never panic on a bad parameter.

use crate::protocol::Rgba;
use std::sync::OnceLock;

/// A colour in OKLCH: lightness 0–1, chroma ≥ 0 (in-gamut sRGB reaches
/// about 0.37), hue in degrees.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Oklch {
    pub l: f64,
    pub c: f64,
    pub h: f64,
}

impl Oklch {
    pub(crate) fn new(l: f64, c: f64, h: f64) -> Self {
        Self {
            l: finite(l).clamp(0.0, 1.0),
            c: finite(c).max(0.0),
            h: finite(h).rem_euclid(360.0),
        }
    }

    /// The same colour with lightness `l`.
    pub(crate) fn with_l(self, l: f64) -> Self {
        Self::new(l, self.c, self.h)
    }

    /// The same colour with chroma `c`.
    pub(crate) fn with_c(self, c: f64) -> Self {
        Self::new(self.l, c, self.h)
    }
}

fn finite(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

fn to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(c: f64) -> f64 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// Linear-light sRGB of an 8-bit channel: a table of
/// `to_linear(v / 255)`, computed once by that same expression, so a
/// lookup is bit-identical to computing it.
fn channel(v: u8) -> f64 {
    static TABLE: OnceLock<[f64; 256]> = OnceLock::new();
    TABLE.get_or_init(|| std::array::from_fn(|i| to_linear(i as f64 / 255.0)))[usize::from(v)]
}

/// The OKLCH value of an sRGB colour (alpha ignored).
pub(crate) fn to_oklch(c: Rgba) -> Oklch {
    let (r, g, b) = (channel(c.r), channel(c.g), channel(c.b));
    let l = 0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b;
    let m = 0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b;
    let s = 0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b;
    let (l, m, s) = (l.cbrt(), m.cbrt(), s.cbrt());
    let ok_l = 0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s;
    let ok_a = 1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s;
    let ok_b = 0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s;
    Oklch::new(ok_l, ok_a.hypot(ok_b), ok_b.atan2(ok_a).to_degrees())
}

/// The cosine and sine of a hue, taken once for a search that varies only
/// lightness or chroma.
#[derive(Clone, Copy)]
struct Hue {
    cos: f64,
    sin: f64,
}

impl Hue {
    fn of(c: Oklch) -> Self {
        Self {
            cos: c.h.to_radians().cos(),
            sin: c.h.to_radians().sin(),
        }
    }
}

/// Linear sRGB of lightness `l` and chroma `c` (both as [`Oklch::new`]
/// leaves them) at `hue`, unclamped (out of gamut when any channel leaves
/// 0–1).
fn linear_rgb_at(l: f64, c: f64, hue: Hue) -> [f64; 3] {
    let (a, b) = (c * hue.cos, c * hue.sin);
    let l_ = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (l - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
    [
        4.076_741_662_1 * l_ - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l_ + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l_ - 0.703_418_614_7 * m + 1.707_614_701_0 * s,
    ]
}

fn in_gamut(rgb: [f64; 3]) -> bool {
    const EPS: f64 = 1e-6;
    rgb.iter().all(|&v| (-EPS..=1.0 + EPS).contains(&v))
}

/// The sRGB colour for `c`, opaque. Out-of-gamut colours keep their
/// lightness and hue and lose chroma until they fit (a binary search), so
/// a ramp step never changes lightness to fit.
pub(crate) fn to_rgba(c: Oklch) -> Rgba {
    #[cfg(test)]
    record::call(record::Call::ToRgba(c));
    let c = Oklch::new(c.l, c.c, c.h);
    rgba_at(c.l, c.c, Hue::of(c))
}

/// [`to_rgba`] of a normalised colour (as [`Oklch::new`] leaves it) whose
/// hue's cosine and sine are already taken.
///
/// The hue is fixed through the gamut search, so its trigonometry is done
/// once rather than per step. `c.with_c(mid)` would leave `l` and `h` as
/// they are (both already normalised) and `mid` too (finite, at least 0),
/// so `linear_rgb_at(l, mid, hue)` is the value the search computed from
/// `c.with_c(mid)` before W6-P, bit for bit; and an in-gamut colour is converted once, not twice.
fn rgba_at(l: f64, c: f64, hue: Hue) -> Rgba {
    let mut rgb = linear_rgb_at(l, c, hue);
    if !in_gamut(rgb) {
        let (mut lo, mut hi) = (0.0, c);
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            if in_gamut(linear_rgb_at(l, mid, hue)) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        rgb = linear_rgb_at(l, lo, hue);
    }
    let byte = |v: f64| (from_linear(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
    Rgba::rgb(byte(rgb[0]), byte(rgb[1]), byte(rgb[2]))
}

/// `fg` drawn over `bg` (straight alpha, sRGB-encoded blending, as
/// platform compositors do for UI); the result has `bg`'s alpha combined.
pub(crate) fn composite(fg: Rgba, bg: Rgba) -> Rgba {
    let a = f64::from(fg.a) / 255.0;
    let mix = |f: u8, b: u8| (f64::from(f) * a + f64::from(b) * (1.0 - a)).round() as u8;
    let alpha = (f64::from(fg.a) + f64::from(bg.a) * (1.0 - a)).round() as u8;
    Rgba::new(mix(fg.r, bg.r), mix(fg.g, bg.g), mix(fg.b, bg.b), alpha)
}

/// WCAG 2 relative luminance (alpha ignored).
pub(crate) fn luminance(c: Rgba) -> f64 {
    0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
}

/// WCAG 2 contrast ratio between two opaque colours, 1–21.
pub(crate) fn contrast_ratio(a: Rgba, b: Rgba) -> f64 {
    ratio_of(luminance(a), luminance(b))
}

/// The contrast ratio of two luminances.
fn ratio_of(la: f64, lb: f64) -> f64 {
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// `c` at alpha `alpha` (0–1).
pub(crate) fn with_alpha(c: Rgba, alpha: f64) -> Rgba {
    Rgba::new(
        c.r,
        c.g,
        c.b,
        (finite(alpha).clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

/// The colour along `seed`'s hue and chroma whose lightness is closest to
/// `seed`'s and that contrasts with the opaque `against` by at least
/// `min`, moving away from `against`. If even black or white cannot reach
/// `min`, the most contrasting end is returned.
pub(crate) fn ensure_contrast(seed: Oklch, against: Rgba, min: f64) -> Rgba {
    #[cfg(test)]
    record::call(record::Call::EnsureContrast(seed, against, min));
    // `against`'s luminance is taken once (every step compares with it);
    // `ratio_of` is `contrast_ratio`'s own arithmetic.
    let lum = luminance(against);
    let passes = |c: Rgba| ratio_of(luminance(c), lum) >= min;
    let rgba = to_rgba(seed);
    if passes(rgba) {
        return rgba;
    }
    // Every colour tried below is `to_rgba(seed.with_l(l))`. Only the
    // lightness varies: the chroma and hue `to_rgba` ends up with (after
    // `with_l` and its own `Oklch::new`, each normalising) are the same
    // for every `l`, and so are the hue's cosine and sine, so they are
    // taken once. Normalising a lightness twice is normalising it once.
    let ray = {
        let once = seed.with_l(0.0);
        Oklch::new(once.l, once.c, once.h)
    };
    let hue = Hue::of(ray);
    let at = |l: f64| rgba_at(Oklch::new(l, ray.c, ray.h).l, ray.c, hue);
    // Move towards black or white, whichever is further from `against`.
    let darker = ratio_of(luminance(Rgba::rgb(0, 0, 0)), lum)
        >= ratio_of(luminance(Rgba::rgb(255, 255, 255)), lum);
    let end = if darker { 0.0 } else { 1.0 };
    let at_end = at(end);
    if !passes(at_end) {
        return at_end;
    }
    // Binary search for the lightness nearest the seed's that passes. The
    // colour at `pass` is kept as the search goes rather than converted
    // again at the end.
    let (mut pass, mut fail, mut found) = (end, seed.l, at_end);
    for _ in 0..24 {
        let mid = (pass + fail) / 2.0;
        let color = at(mid);
        if passes(color) {
            (pass, found) = (mid, color);
        } else {
            fail = mid;
        }
    }
    found
}

/// The arguments of every [`to_rgba`] and [`ensure_contrast`] call on
/// this thread while recording, for the byte-identity tests
/// (`identity_tests.rs`): they compare these functions with their
/// pre-W6-P versions on exactly what the kits ask for.
#[cfg(test)]
pub(crate) mod record {
    use super::{Oklch, Rgba};
    use std::cell::RefCell;

    #[derive(Clone, Copy, Debug)]
    pub(crate) enum Call {
        ToRgba(Oklch),
        EnsureContrast(Oklch, Rgba, f64),
    }

    thread_local! {
        static CALLS: RefCell<Option<Vec<Call>>> = const { RefCell::new(None) };
    }

    pub(super) fn call(call: Call) {
        CALLS.with(|c| {
            if let Some(calls) = c.borrow_mut().as_mut() {
                calls.push(call);
            }
        });
    }

    /// The calls `f` makes on this thread.
    pub(crate) fn calls_in(f: impl FnOnce()) -> Vec<Call> {
        CALLS.with(|c| *c.borrow_mut() = Some(Vec::new()));
        f();
        CALLS.with(|c| c.borrow_mut().take()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_round_trips_through_oklch() {
        for c in [
            Rgba::rgb(0, 0, 0),
            Rgba::rgb(255, 255, 255),
            Rgba::rgb(58, 90, 216),
            Rgba::rgb(255, 59, 48),
            Rgba::rgb(0, 120, 212),
            Rgba::rgb(17, 200, 99),
        ] {
            assert_eq!(to_rgba(to_oklch(c)), c, "{c:?}");
        }
    }

    #[test]
    fn known_oklch_values() {
        let white = to_oklch(Rgba::rgb(255, 255, 255));
        assert!((white.l - 1.0).abs() < 1e-4 && white.c < 1e-4);
        // Pure sRGB red is L 0.628, C 0.258, h 29.2 in OKLCH.
        let red = to_oklch(Rgba::rgb(255, 0, 0));
        assert!((red.l - 0.628).abs() < 1e-3, "{red:?}");
        assert!((red.c - 0.258).abs() < 1e-3, "{red:?}");
        assert!((red.h - 29.2).abs() < 0.2, "{red:?}");
    }

    #[test]
    fn out_of_gamut_colours_keep_lightness_and_hue() {
        let wild = Oklch::new(0.6, 0.9, 140.0);
        let fitted = to_oklch(to_rgba(wild));
        assert!((fitted.l - 0.6).abs() < 0.01, "{fitted:?}");
        assert!((fitted.h - 140.0).abs() < 2.0, "{fitted:?}");
        assert!(fitted.c < 0.9);
    }

    #[test]
    fn contrast_matches_wcag_reference_values() {
        let black = Rgba::rgb(0, 0, 0);
        let white = Rgba::rgb(255, 255, 255);
        assert!((contrast_ratio(black, white) - 21.0).abs() < 1e-9);
        assert!((contrast_ratio(white, white) - 1.0).abs() < 1e-9);
        // #767676 on white is the classic 4.54:1.
        let grey = Rgba::rgb(0x76, 0x76, 0x76);
        assert!((contrast_ratio(grey, white) - 4.54).abs() < 0.01);
    }

    #[test]
    fn ensure_contrast_reaches_the_minimum_or_the_end() {
        let pale = to_oklch(Rgba::rgb(160, 190, 255));
        let white = Rgba::rgb(255, 255, 255);
        let fixed = ensure_contrast(pale, white, 4.5);
        assert!(contrast_ratio(fixed, white) >= 4.5);
        // Unreachable: 30:1 is beyond black on white, so black comes back.
        assert_eq!(
            luminance(ensure_contrast(pale, white, 30.0)),
            luminance(to_rgba(pale.with_l(0.0)))
        );
    }

    #[test]
    fn non_finite_input_never_panics() {
        let c = Oklch::new(f64::NAN, f64::INFINITY, f64::NEG_INFINITY);
        let _ = to_rgba(c);
        let _ = ensure_contrast(c, Rgba::rgb(10, 10, 10), f64::NAN);
        let _ = with_alpha(Rgba::rgb(1, 2, 3), f64::NAN);
    }
}
