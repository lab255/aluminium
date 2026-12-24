//! W6-P: the faster `to_rgba` and `ensure_contrast` give byte-identical
//! results. The functions as they were before W6-P are kept here verbatim
//! (`reference`) and compared with the current ones on:
//!
//! - every call the built-in kits make while building, on every platform,
//!   at standard and high contrast (recorded as the kits build);
//! - a seeded random sweep, out-of-range and non-finite values included;
//! - a dense grid of sRGB colours, round-tripped through OKLCH.

use super::build;
use super::color_space::record::{calls_in, Call};
use super::color_space::{ensure_contrast, to_oklch, to_rgba, Oklch};
use super::{built_in_kits, Contrast};
use crate::protocol::Rgba;
use crate::theme::Platform;

/// The colour-space functions exactly as they were before W6-P.
mod reference {
    use super::{Oklch, Rgba};

    fn finite(v: f64) -> f64 {
        if v.is_finite() {
            v
        } else {
            0.0
        }
    }

    fn new(l: f64, c: f64, h: f64) -> Oklch {
        Oklch {
            l: finite(l).clamp(0.0, 1.0),
            c: finite(c).max(0.0),
            h: finite(h).rem_euclid(360.0),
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

    fn channel(v: u8) -> f64 {
        to_linear(f64::from(v) / 255.0)
    }

    fn linear_rgb(c: Oklch) -> [f64; 3] {
        let (a, b) = (c.c * c.h.to_radians().cos(), c.c * c.h.to_radians().sin());
        let l = (c.l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
        let m = (c.l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
        let s = (c.l - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
        [
            4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
            -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
            -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701_0 * s,
        ]
    }

    fn in_gamut(rgb: [f64; 3]) -> bool {
        const EPS: f64 = 1e-6;
        rgb.iter().all(|&v| (-EPS..=1.0 + EPS).contains(&v))
    }

    pub(super) fn to_rgba(c: Oklch) -> Rgba {
        let c = new(c.l, c.c, c.h);
        let rgb = if in_gamut(linear_rgb(c)) {
            linear_rgb(c)
        } else {
            let (mut lo, mut hi) = (0.0, c.c);
            for _ in 0..24 {
                let mid = (lo + hi) / 2.0;
                if in_gamut(linear_rgb(new(c.l, mid, c.h))) {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            linear_rgb(new(c.l, lo, c.h))
        };
        let byte = |v: f64| (from_linear(v.clamp(0.0, 1.0)) * 255.0).round() as u8;
        Rgba::rgb(byte(rgb[0]), byte(rgb[1]), byte(rgb[2]))
    }

    fn luminance(c: Rgba) -> f64 {
        0.2126 * channel(c.r) + 0.7152 * channel(c.g) + 0.0722 * channel(c.b)
    }

    fn contrast_ratio(a: Rgba, b: Rgba) -> f64 {
        let (la, lb) = (luminance(a), luminance(b));
        let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
        (hi + 0.05) / (lo + 0.05)
    }

    pub(super) fn ensure_contrast(seed: Oklch, against: Rgba, min: f64) -> Rgba {
        let with_l = |l: f64| new(l, seed.c, seed.h);
        let rgba = to_rgba(seed);
        if contrast_ratio(rgba, against) >= min {
            return rgba;
        }
        let darker = contrast_ratio(Rgba::rgb(0, 0, 0), against)
            >= contrast_ratio(Rgba::rgb(255, 255, 255), against);
        let end = if darker { 0.0 } else { 1.0 };
        if contrast_ratio(to_rgba(with_l(end)), against) < min {
            return to_rgba(with_l(end));
        }
        let (mut pass, mut fail) = (end, seed.l);
        for _ in 0..24 {
            let mid = (pass + fail) / 2.0;
            if contrast_ratio(to_rgba(with_l(mid)), against) >= min {
                pass = mid;
            } else {
                fail = mid;
            }
        }
        to_rgba(with_l(pass))
    }
}

/// The two versions agree on `call`; a description of the difference if
/// not.
fn check(call: Call) -> Result<(), String> {
    match call {
        Call::ToRgba(c) => {
            let (new, old) = (to_rgba(c), reference::to_rgba(c));
            (new == old)
                .then_some(())
                .ok_or(format!("to_rgba({c:?}): {new:?}, was {old:?}"))
        }
        Call::EnsureContrast(seed, against, min) => {
            let new = ensure_contrast(seed, against, min);
            let old = reference::ensure_contrast(seed, against, min);
            (new == old).then_some(()).ok_or(format!(
                "ensure_contrast({seed:?}, {against:?}, {min}): {new:?}, was {old:?}"
            ))
        }
    }
}

fn check_all(calls: impl IntoIterator<Item = Call>) -> usize {
    let mut count = 0;
    let failures: Vec<String> = calls
        .into_iter()
        .inspect(|_| count += 1)
        .filter_map(|c| check(c).err())
        .take(20)
        .collect();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    count
}

const PLATFORMS: [Platform; 3] = [Platform::MacOS, Platform::Windows, Platform::Linux];

#[test]
fn every_call_the_built_in_kits_make_is_byte_identical() {
    let mut calls = Vec::new();
    for kit in built_in_kits() {
        for contrast in [Contrast::System, Contrast::Standard, Contrast::High] {
            let kit = kit.clone().contrast(contrast);
            for platform in PLATFORMS {
                calls.extend(calls_in(|| {
                    let _ = build::build(&kit, platform);
                }));
            }
        }
    }
    let ensure = calls
        .iter()
        .filter(|c| matches!(c, Call::EnsureContrast(..)))
        .count();
    assert!(ensure > 100, "only {ensure} ensure_contrast calls recorded");
    let checked = check_all(calls);
    assert!(checked > 1000, "only {checked} calls recorded");
}

/// A small deterministic generator (xorshift64*), so the sweep is the same
/// on every run and platform.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// Uniform in `lo..hi`.
    fn range(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (self.next() >> 11) as f64 / (1u64 << 53) as f64 * (hi - lo)
    }

    fn byte(&mut self) -> u8 {
        (self.next() >> 56) as u8
    }

    /// Mostly in range, sometimes out of it or not finite.
    fn wild(&mut self, lo: f64, hi: f64) -> f64 {
        match self.next() % 64 {
            0 => f64::NAN,
            1 => f64::INFINITY,
            2 => f64::NEG_INFINITY,
            3 => -0.0,
            4 => lo,
            5 => hi,
            6..=9 => self.range(lo - (hi - lo), hi + (hi - lo)),
            _ => self.range(lo, hi),
        }
    }

    fn oklch(&mut self) -> Oklch {
        // A raw value, as the kits' own constants and `terminal.rs`'s
        // seeds are: not necessarily normalised.
        Oklch {
            l: self.wild(0.0, 1.0),
            c: self.wild(0.0, 0.4),
            h: self.wild(0.0, 360.0),
        }
    }
}

#[test]
fn a_seeded_random_sweep_is_byte_identical() {
    let mut rng = Rng(0x5eed_0fa1_u64);
    // Debug builds run the reference too; these counts keep the test to
    // a few seconds there.
    let to_rgba_calls = (0..200_000).map(|_| Call::ToRgba(rng.oklch()));
    let mut rng2 = Rng(0x00c0_ffee);
    let ensure_calls = (0..20_000).map(|_| {
        let seed = rng2.oklch();
        let against = Rgba::rgb(rng2.byte(), rng2.byte(), rng2.byte());
        let min = match rng2.next() % 8 {
            0 => 1.5,
            1 => 3.0,
            2 => 4.5,
            3 => 7.0,
            4 => 30.0,
            5 => f64::NAN,
            _ => rng2.range(1.0, 21.0),
        };
        Call::EnsureContrast(seed, against, min)
    });
    assert_eq!(check_all(to_rgba_calls), 200_000);
    assert_eq!(check_all(ensure_calls), 20_000);
}

#[test]
fn a_dense_srgb_grid_round_trips_byte_identically() {
    let steps = (0..=255u8).step_by(5).chain([254, 255]);
    let mut calls = Vec::new();
    for r in steps.clone() {
        for g in steps.clone() {
            for b in steps.clone() {
                let c = to_oklch(Rgba::rgb(r, g, b));
                calls.push(Call::ToRgba(c));
                // Pushed out of gamut: the chroma search runs.
                calls.push(Call::ToRgba(Oklch { c: c.c + 0.1, ..c }));
            }
        }
    }
    // Every grey and primary against white, black and mid grey.
    for v in 0..=255u8 {
        for against in [
            Rgba::rgb(255, 255, 255),
            Rgba::rgb(0, 0, 0),
            Rgba::rgb(119, 119, 119),
        ] {
            for c in [
                Rgba::rgb(v, v, v),
                Rgba::rgb(v, 0, 0),
                Rgba::rgb(0, v, 0),
                Rgba::rgb(0, 0, v),
            ] {
                calls.push(Call::EnsureContrast(to_oklch(c), against, 4.5));
                calls.push(Call::EnsureContrast(to_oklch(c), against, 3.0));
            }
        }
    }
    check_all(calls);
}
