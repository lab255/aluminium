//! The perceptual pixel comparison and its tolerance policy
//! (`DESIGN_SYSTEM.md` §9.2).
//!
//! * A pixel **differs** when its colour difference is above
//!   [`Tolerance::delta_e`], measured as CIEDE2000 in CIELAB, after both
//!   pixels are composited over white (so a transparent pixel compares as
//!   what a reader sees).
//! * A differing pixel that is **anti-aliased** in either image (an edge
//!   pixel between a darker and a brighter neighbour, each of which sits in
//!   a flat area: the test pixelmatch uses) is ignored: text rasterisation
//!   and subpixel positioning move these without anything having changed.
//! * A scene **fails** when more than [`Tolerance::max_fraction`] of its
//!   pixels differ, or when any 8-connected region of differing pixels
//!   covers more than [`Tolerance::max_region`] device pixels (§9.2: the
//!   threshold is in device pixels at every scale).
//!
//! The layout must have matched before pixels are compared (see
//! [`super::compare`]); a size difference fails outright.

use super::Image;

/// The thresholds. [`Tolerance::default`] is the policy's starting values,
/// tuned in `tests/visual_tolerance.rs`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Tolerance {
    /// A pixel differs above this CIEDE2000 distance.
    pub delta_e: f64,
    /// Fail when more than this fraction of pixels differs (0.001 = 0.1%).
    pub max_fraction: f64,
    /// Fail when a connected differing region exceeds this many device
    /// pixels, whatever the capture's scale.
    pub max_region: f64,
    /// Ignore anti-aliased edge pixels.
    pub ignore_antialiasing: bool,
}

impl Default for Tolerance {
    fn default() -> Self {
        Self {
            delta_e: 2.0,
            max_fraction: 0.001,
            max_region: 16.0,
            ignore_antialiasing: true,
        }
    }
}

/// The outcome of comparing two images.
#[derive(Clone, PartialEq, Debug)]
pub struct Diff {
    /// The images differ in size; nothing else was compared.
    pub size_mismatch: Option<((u32, u32), (u32, u32))>,
    pub total: u64,
    /// Pixels above the threshold and not anti-aliased.
    pub differing: u64,
    /// Pixels above the threshold but ignored as anti-aliasing.
    pub antialiased: u64,
    /// The largest connected differing region, in device pixels.
    pub largest_region: f64,
    /// Its bounding box in device pixels: `(x, y, width, height)`.
    pub largest_region_bounds: Option<(u32, u32, u32, u32)>,
    /// The largest colour difference seen.
    pub max_delta_e: f64,
    /// Whether the scene fails under the tolerance.
    pub failed: bool,
    /// The actual image, faded, with differing pixels red and ignored
    /// anti-aliased pixels yellow.
    pub mask: Option<Image>,
}

impl Diff {
    pub fn fraction(&self) -> f64 {
        if self.total == 0 {
            0.0
        } else {
            self.differing as f64 / self.total as f64
        }
    }

    /// One line for logs and the report.
    pub fn summary(&self) -> String {
        if let Some((a, b)) = self.size_mismatch {
            return format!(
                "size differs: baseline {}x{}, actual {}x{}",
                a.0, a.1, b.0, b.1
            );
        }
        format!(
            "{} of {} pixels differ ({:.4}%), {} anti-aliased ignored, largest region {:.0} px, max ΔE {:.2}",
            self.differing,
            self.total,
            self.fraction() * 100.0,
            self.antialiased,
            self.largest_region,
            self.max_delta_e
        )
    }
}

/// Compare `actual` with `baseline` under `tolerance`.
pub fn diff(baseline: &Image, actual: &Image, tolerance: &Tolerance) -> Diff {
    if (baseline.width, baseline.height) != (actual.width, actual.height) {
        return Diff {
            size_mismatch: Some((
                (baseline.width, baseline.height),
                (actual.width, actual.height),
            )),
            total: 0,
            differing: 0,
            antialiased: 0,
            largest_region: 0.0,
            largest_region_bounds: None,
            max_delta_e: 0.0,
            failed: true,
            mask: None,
        };
    }
    let (w, h) = (actual.width, actual.height);
    let lab_a: Vec<[f64; 3]> = lab_image(baseline);
    let lab_b: Vec<[f64; 3]> = lab_image(actual);
    // 0: same, 1: differs, 2: anti-aliased.
    let mut state = vec![0u8; (w * h) as usize];
    let mut max_delta_e = 0.0f64;
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let d = ciede2000(lab_a[i], lab_b[i]);
            max_delta_e = max_delta_e.max(d);
            if d <= tolerance.delta_e {
                continue;
            }
            let aa = tolerance.ignore_antialiasing
                && (antialiased(&lab_a, &lab_b, w, h, x, y, tolerance.delta_e)
                    || antialiased(&lab_b, &lab_a, w, h, x, y, tolerance.delta_e));
            state[i] = if aa { 2 } else { 1 };
        }
    }
    let differing = state.iter().filter(|s| **s == 1).count() as u64;
    let antialiased = state.iter().filter(|s| **s == 2).count() as u64;
    let (largest, bounds) = largest_region(&state, w, h);
    let largest_region = largest as f64;
    let total = u64::from(w) * u64::from(h);
    let fraction = if total == 0 {
        0.0
    } else {
        differing as f64 / total as f64
    };
    let failed = fraction > tolerance.max_fraction || largest_region > tolerance.max_region;
    let mut mask = actual.clone();
    for (i, px) in mask.pixels.chunks_mut(4).enumerate() {
        let faded = |v: u8| 255 - (255 - v) / 4;
        match state[i] {
            1 => px.copy_from_slice(&[230, 0, 0, 255]),
            2 => px.copy_from_slice(&[255, 200, 0, 255]),
            _ => {
                px[0] = faded(px[0]);
                px[1] = faded(px[1]);
                px[2] = faded(px[2]);
                px[3] = 255;
            }
        }
    }
    Diff {
        size_mismatch: None,
        total,
        differing,
        antialiased,
        largest_region,
        largest_region_bounds: bounds,
        max_delta_e,
        failed,
        mask: Some(mask),
    }
}

/// Every pixel in CIELAB, composited over white first.
fn lab_image(image: &Image) -> Vec<[f64; 3]> {
    image
        .pixels
        .chunks(4)
        .map(|p| {
            let a = f64::from(p[3]) / 255.0;
            let over_white = |v: u8| f64::from(v) * a + 255.0 * (1.0 - a);
            srgb_to_lab(over_white(p[0]), over_white(p[1]), over_white(p[2]))
        })
        .collect()
}

/// sRGB (0–255) to CIELAB under D65.
pub fn srgb_to_lab(r: f64, g: f64, b: f64) -> [f64; 3] {
    let lin = |v: f64| {
        let s = v / 255.0;
        if s <= 0.040_45 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (lin(r), lin(g), lin(b));
    let x = (0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b) / 0.950_47;
    let y = 0.212_672_9 * r + 0.715_152_2 * g + 0.072_175_0 * b;
    let z = (0.019_333_9 * r + 0.119_192 * g + 0.950_304_1 * b) / 1.088_83;
    let f = |t: f64| {
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            (24389.0 / 27.0 * t + 16.0) / 116.0
        }
    };
    let (fx, fy, fz) = (f(x), f(y), f(z));
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// The CIEDE2000 colour difference (Sharma, Wu and Dalal's formulation).
pub fn ciede2000(lab1: [f64; 3], lab2: [f64; 3]) -> f64 {
    use std::f64::consts::PI;
    let [l1, a1, b1] = lab1;
    let [l2, a2, b2] = lab2;
    let c1 = (a1 * a1 + b1 * b1).sqrt();
    let c2 = (a2 * a2 + b2 * b2).sqrt();
    let c_bar = (c1 + c2) / 2.0;
    let c7 = c_bar.powi(7);
    let g = 0.5 * (1.0 - (c7 / (c7 + 25f64.powi(7))).sqrt());
    let a1p = (1.0 + g) * a1;
    let a2p = (1.0 + g) * a2;
    let c1p = (a1p * a1p + b1 * b1).sqrt();
    let c2p = (a2p * a2p + b2 * b2).sqrt();
    let hue = |b: f64, a: f64| {
        if b == 0.0 && a == 0.0 {
            0.0
        } else {
            let h = b.atan2(a).to_degrees();
            if h < 0.0 {
                h + 360.0
            } else {
                h
            }
        }
    };
    let h1p = hue(b1, a1p);
    let h2p = hue(b2, a2p);
    let dl = l2 - l1;
    let dc = c2p - c1p;
    let dh = if c1p * c2p == 0.0 {
        0.0
    } else if (h2p - h1p).abs() <= 180.0 {
        h2p - h1p
    } else if h2p - h1p > 180.0 {
        h2p - h1p - 360.0
    } else {
        h2p - h1p + 360.0
    };
    let d_h = 2.0 * (c1p * c2p).sqrt() * (dh.to_radians() / 2.0).sin();
    let l_bar = (l1 + l2) / 2.0;
    let cp_bar = (c1p + c2p) / 2.0;
    let hp_bar = if c1p * c2p == 0.0 {
        h1p + h2p
    } else if (h1p - h2p).abs() <= 180.0 {
        (h1p + h2p) / 2.0
    } else if h1p + h2p < 360.0 {
        (h1p + h2p + 360.0) / 2.0
    } else {
        (h1p + h2p - 360.0) / 2.0
    };
    let t = 1.0 - 0.17 * (hp_bar - 30.0).to_radians().cos()
        + 0.24 * (2.0 * hp_bar).to_radians().cos()
        + 0.32 * (3.0 * hp_bar + 6.0).to_radians().cos()
        - 0.20 * (4.0 * hp_bar - 63.0).to_radians().cos();
    let d_theta = 30.0 * (-((hp_bar - 275.0) / 25.0).powi(2)).exp();
    let cp7 = cp_bar.powi(7);
    let r_c = 2.0 * (cp7 / (cp7 + 25f64.powi(7))).sqrt();
    let l50 = (l_bar - 50.0).powi(2);
    let s_l = 1.0 + 0.015 * l50 / (20.0 + l50).sqrt();
    let s_c = 1.0 + 0.045 * cp_bar;
    let s_h = 1.0 + 0.015 * cp_bar * t;
    let r_t = -(2.0 * d_theta * PI / 180.0).sin() * r_c;
    let (tl, tc, th) = (dl / s_l, dc / s_c, d_h / s_h);
    (tl * tl + tc * tc + th * th + r_t * tc * th).sqrt()
}

/// Whether the pixel at `(x, y)` of `img` looks anti-aliased: pixelmatch's
/// test. Among its eight neighbours, at most two equal it; it has both a
/// darker and a brighter neighbour; and the darkest or the brightest of
/// those sits in a flat area in both images (three or more equal
/// neighbours), so the pixel is a blend between two solid regions.
fn antialiased(
    img: &[[f64; 3]],
    other: &[[f64; 3]],
    w: u32,
    h: u32,
    x: u32,
    y: u32,
    delta_e: f64,
) -> bool {
    let at = |x: u32, y: u32| img[(y * w + x) as usize];
    let center = at(x, y);
    let mut equal = if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
        1
    } else {
        0
    };
    let (mut min, mut max) = (0.0f64, 0.0f64);
    let (mut min_at, mut max_at) = (None, None);
    for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
        for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
            if (nx, ny) == (x, y) {
                continue;
            }
            let n = at(nx, ny);
            let dl = n[0] - center[0];
            if ciede2000(center, n) <= delta_e / 4.0 {
                equal += 1;
                if equal > 2 {
                    return false;
                }
                continue;
            }
            if dl < min {
                min = dl;
                min_at = Some((nx, ny));
            } else if dl > max {
                max = dl;
                max_at = Some((nx, ny));
            }
        }
    }
    let (Some(dark), Some(bright)) = (min_at, max_at) else {
        return false;
    };
    let flat = |data: &[[f64; 3]], (px, py): (u32, u32)| {
        let c = data[(py * w + px) as usize];
        let mut same = if px == 0 || py == 0 || px == w - 1 || py == h - 1 {
            1
        } else {
            0
        };
        for ny in py.saturating_sub(1)..=(py + 1).min(h - 1) {
            for nx in px.saturating_sub(1)..=(px + 1).min(w - 1) {
                if (nx, ny) != (px, py)
                    && ciede2000(c, data[(ny * w + nx) as usize]) <= delta_e / 4.0
                {
                    same += 1;
                }
            }
        }
        same >= 3
    };
    (flat(img, dark) && flat(other, dark)) || (flat(img, bright) && flat(other, bright))
}

/// The size of the largest 8-connected region of differing pixels (state
/// 1), in device pixels, and its bounding box.
fn largest_region(state: &[u8], w: u32, h: u32) -> (u64, Option<(u32, u32, u32, u32)>) {
    let mut seen = vec![false; state.len()];
    let mut best = (0u64, None);
    let mut stack = Vec::new();
    for start in 0..state.len() {
        if state[start] != 1 || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        let (mut count, mut x0, mut y0, mut x1, mut y1) = (0u64, u32::MAX, u32::MAX, 0, 0);
        while let Some(i) = stack.pop() {
            count += 1;
            let (x, y) = (i as u32 % w, i as u32 / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    let j = (ny * w + nx) as usize;
                    if state[j] == 1 && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                }
            }
        }
        if count > best.0 {
            best = (count, Some((x0, y0, x1 - x0 + 1, y1 - y0 + 1)));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sharma, Wu and Dalal (2005), table 1: pairs 1, 7, 17 and 25.
    #[test]
    fn ciede2000_matches_the_reference_data() {
        let cases = [
            ([50.0, 2.6772, -79.7751], [50.0, 0.0, -82.7485], 2.0425),
            ([50.0, 0.0, 0.0], [50.0, -1.0, 2.0], 2.3669),
            ([50.0, 2.5, 0.0], [73.0, 25.0, -18.0], 27.1492),
            (
                [60.2574, -34.0099, 36.2677],
                [60.4626, -34.1751, 39.4387],
                1.2644,
            ),
        ];
        for (a, b, want) in cases {
            let got = ciede2000(a, b);
            assert!((got - want).abs() < 1e-4, "{a:?} {b:?}: {got} != {want}");
        }
    }

    #[test]
    fn identical_images_pass_and_a_size_change_fails() {
        let a = Image::filled(20, 10, [200, 200, 200, 255]);
        let d = diff(&a, &a, &Tolerance::default());
        assert!(!d.failed && d.differing == 0);
        let b = Image::filled(21, 10, [200, 200, 200, 255]);
        assert!(diff(&a, &b, &Tolerance::default()).failed);
    }

    #[test]
    fn a_change_below_the_threshold_is_not_a_difference() {
        let a = Image::filled(10, 10, [128, 128, 128, 255]);
        let b = Image::filled(10, 10, [129, 129, 129, 255]);
        let d = diff(&a, &b, &Tolerance::default());
        assert_eq!(d.differing, 0, "{}", d.summary());
    }

    #[test]
    fn a_region_over_16_square_points_fails_even_when_the_fraction_is_small() {
        let a = Image::filled(400, 400, [255, 255, 255, 255]);
        let mut b = a.clone();
        // 5×5 = 25 px of solid change: 0.016% of the pixels.
        b.fill_rect(100, 100, 5, 5, [0, 0, 0, 255]);
        let d = diff(&a, &b, &Tolerance::default());
        assert!(d.failed, "{}", d.summary());
        assert_eq!(d.largest_region, 25.0);
        // 4×4 = 16 px passes.
        let mut c = a.clone();
        c.fill_rect(100, 100, 4, 4, [0, 0, 0, 255]);
        assert!(!diff(&a, &c, &Tolerance::default()).failed);
    }

    #[test]
    fn regions_are_counted_in_device_pixels_at_every_scale() {
        for scale in [1.0, 1.5, 2.0] {
            let mut a = Image::filled(200, 200, [255, 255, 255, 255]);
            a.scale = scale;
            // A contiguous 5×4 patch: 20 device pixels, 0.05% of the image
            // (under the fraction), over the 16-pixel region at any scale.
            let mut b = a.clone();
            b.fill_rect(50, 50, 5, 4, [0, 0, 0, 255]);
            let d = diff(&a, &b, &Tolerance::default());
            assert_eq!(d.largest_region, 20.0, "at {scale}x");
            assert!(d.failed, "at {scale}x: {}", d.summary());
            // 4×4 = 16 device pixels passes.
            let mut c = a.clone();
            c.fill_rect(50, 50, 4, 4, [0, 0, 0, 255]);
            assert!(!diff(&a, &c, &Tolerance::default()).failed, "at {scale}x");
        }
    }

    #[test]
    fn many_scattered_pixels_fail_on_the_fraction() {
        let a = Image::filled(100, 100, [255, 255, 255, 255]);
        let mut b = a.clone();
        // 20 isolated pixels: 0.2% > 0.1%, every region 1 px.
        for i in 0..20 {
            b.set_pixel(i * 5, (i * 3) % 100, [0, 0, 0, 255]);
        }
        let d = diff(&a, &b, &Tolerance::default());
        assert!(d.failed, "{}", d.summary());
        assert!(d.largest_region <= 1.0);
    }

    #[test]
    fn an_antialiased_edge_shift_is_ignored() {
        // A black square on white, then the same with one edge column a
        // mid-grey blend: the grey pixels sit between flat black and flat
        // white, so they are anti-aliasing.
        let mut a = Image::filled(40, 40, [255, 255, 255, 255]);
        a.fill_rect(10, 10, 10, 20, [0, 0, 0, 255]);
        let mut b = a.clone();
        for y in 10..30 {
            b.set_pixel(20, y, [128, 128, 128, 255]);
        }
        let d = diff(&a, &b, &Tolerance::default());
        assert_eq!(d.differing, 0, "{}", d.summary());
        assert_eq!(d.antialiased, 20);
        assert!(!d.failed);
        // Without the anti-aliasing rule, the same change is a 20 px
        // region and fails.
        let strict = Tolerance {
            ignore_antialiasing: false,
            ..Tolerance::default()
        };
        assert!(diff(&a, &b, &strict).failed);
    }
}
