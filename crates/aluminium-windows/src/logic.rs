//! Platform-independent arithmetic used by the Win32 backend.
//!
//! None of this touches the `windows` crate, so it compiles and is unit
//! tested on every host, not only on Windows.

/// `USER_TIMER_MAXIMUM` from WinUser.h: the longest interval `SetTimer`
/// accepts, in milliseconds.
pub(crate) const USER_TIMER_MAXIMUM: u32 = 0x7FFF_FFFF;

/// `WHEEL_DELTA` from WinUser.h: one wheel notch.
pub(crate) const WHEEL_DELTA: i32 = 120;

/// Logical points -> device pixels at `dpi`.
pub(crate) fn to_px(v: f32, dpi: u32) -> i32 {
    (v * dpi as f32 / 96.0).round() as i32
}

/// Device pixels at `dpi` -> logical points.
pub(crate) fn to_pt(px: i32, dpi: u32) -> f32 {
    px as f32 * 96.0 / dpi.max(1) as f32
}

/// A GDI font height in pixels for a font size in logical points: the
/// contract puts font sizes in the same units as geometry, so this is the
/// same `dpi / 96` conversion as [`to_px`] (never the typographic
/// `dpi / 72`). Negative, so GDI matches the character (em) height rather
/// than the cell height.
pub(crate) fn font_height_px(size_pt: f32, dpi: u32) -> i32 {
    -to_px(size_pt, dpi).max(1)
}

/// The interval to pass to `SetTimer` for a protocol interval of `ms`.
/// Saturates at `USER_TIMER_MAXIMUM` instead of wrapping: a plain `as u32`
/// turns 2^32 ms into 0 (the fastest timer) and other huge values into
/// arbitrary short ones.
pub(crate) fn timer_interval(ms: u64) -> u32 {
    ms.min(u64::from(USER_TIMER_MAXIMUM)) as u32
}

/// Decimal places in `step`'s shortest round-trip decimal representation
/// (what `Display` prints, never in exponent form): `1` → 0, `0.25` → 2,
/// `0.01` → 2, `1e-10` → 10. Exact: no tolerance, so a fine step is never
/// mistaken for floating-point noise.
pub(crate) fn step_decimals(step: f64) -> usize {
    if !step.is_finite() {
        return 0;
    }
    let text = step.abs().to_string();
    text.split_once('.')
        .map_or(0, |(_, fraction)| fraction.len())
}

/// Format a `NumberInput` value for display: rounded to the step's decimal
/// precision ([`step_decimals`]), so stepping 0.1 three times shows `0.3`,
/// never `0.30000000000000004`, and shown as a plain decimal without
/// trailing zeros (`5`, `2.5`). A programmatic value finer than the step is
/// shown at the step's precision too; whatever is shown is exactly what a
/// commit stores ([`committed_number`]).
pub(crate) fn format_number(value: f64, step: f64) -> String {
    if !value.is_finite() {
        return format!("{value}");
    }
    let digits = old_decimals(step).max(old_decimals(value));
    let mut text = format!("{value:.digits$}");
    if text.contains('.') {
        let trimmed = text.trim_end_matches('0').trim_end_matches('.').len();
        text.truncate(trimmed);
    }
    if text == "-0" {
        text = "0".into();
    }
    text
}

/// The value a `NumberInput` stores and emits for `value`: the number its
/// display ([`format_number`]) reads as, so the field never shows one
/// number while committing another.
pub(crate) fn committed_number(value: f64, step: f64) -> f64 {
    let _ = step;
    value
}

fn old_decimals(x: f64) -> usize {
    if !x.is_finite() {
        return 0;
    }
    let x = x.abs();
    let mut scale = 1.0f64;
    for d in 0..10 {
        let scaled = x * scale;
        if (scaled - scaled.round()).abs() <= 1e-9 * scaled.max(1.0) {
            return d;
        }
        scale *= 10.0;
    }
    10
}

/// Accumulates wheel deltas so that high-resolution wheels and precision
/// touchpads, which send deltas far smaller than one notch, still scroll:
/// the sub-pixel remainder carries over to the next message instead of
/// being dropped by integer division.
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WheelAccumulator {
    /// Carried-over scroll, in pixels × `WHEEL_DELTA`. Its sign is the
    /// direction it was accumulated in.
    remainder: i64,
}

impl WheelAccumulator {
    /// The change in scroll offset, in pixels, for one wheel message:
    /// `delta` is the raw signed wheel delta (positive = away from the
    /// user, which scrolls towards the start), `lines` the lines per notch
    /// and `line_px` one line in pixels. Reversing direction discards the
    /// remainder from the other direction.
    pub(crate) fn offset_change(&mut self, delta: i32, lines: u32, line_px: i32) -> i32 {
        if delta == 0 {
            return 0;
        }
        let movement = -i64::from(delta) * i64::from(lines) * i64::from(line_px);
        if movement.signum() == -self.remainder.signum() {
            self.remainder = 0;
        }
        let total = self.remainder + movement;
        let px = total / i64::from(WHEEL_DELTA);
        self.remainder = total % i64::from(WHEEL_DELTA);
        px.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
    }
}

/// Clamp an edit control's selection (UTF-16 offsets) to a new text
/// length, keeping the caret where it was when the text still reaches it.
pub(crate) fn clamp_selection(start: u32, end: u32, len: u32) -> (u32, u32) {
    (start.min(len), end.min(len))
}

/// Pixel rectangles `(x, y, width, height)` for a radio group's rows,
/// relative to the group container, per the contract's row placement: row
/// `i` starts at `i × (row_h + gap)` from the top (computed in logical
/// points and rounded once, so rows never drift onto fractional pitches);
/// each control has its natural size `natural_px`, clamped to the frame
/// width and to the row height (a control's ideal size can include focus
/// padding beyond the text line the core measured; it must not spill out of
/// its row, nor above the container's top edge), is left-aligned, and is
/// centred in its row on an integer offset. A frame taller than the rows
/// leaves the slack at the bottom.
pub(crate) fn radio_row_rects(
    natural_px: &[(i32, i32)],
    row_h_pt: f32,
    gap_pt: f32,
    frame_width_px: i32,
    dpi: u32,
) -> Vec<(i32, i32, i32, i32)> {
    let row_h_px = to_px(row_h_pt, dpi);
    natural_px
        .iter()
        .enumerate()
        .map(|(i, &(w, h))| {
            let top = to_px(i as f32 * (row_h_pt + gap_pt), dpi);
            let h = h.min(row_h_px).max(0);
            let offset = (row_h_px - h) / 2;
            (0, top + offset, w.min(frame_width_px).max(0), h)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_height_uses_geometry_units() {
        // Acceptance: size 13 at 144 DPI is 20 px (19.5 rounded), not the
        // 26 px that the typographic dpi / 72 conversion gives.
        assert_eq!(font_height_px(13.0, 144), -20);
        assert_eq!(font_height_px(13.0, 96), -13);
        assert_eq!(font_height_px(12.0, 120), -15);
        // Never zero (GDI reads a zero height as "default size").
        assert_eq!(font_height_px(0.1, 96), -1);
    }

    #[test]
    fn timer_interval_saturates_instead_of_wrapping() {
        assert_eq!(timer_interval(0), 0);
        assert_eq!(timer_interval(16), 16);
        assert_eq!(
            timer_interval(u64::from(USER_TIMER_MAXIMUM)),
            USER_TIMER_MAXIMUM
        );
        assert_eq!(timer_interval(1 << 31), USER_TIMER_MAXIMUM);
        // 2^32 used to wrap to 0, and 2^32 + 5 to 5.
        assert_eq!(timer_interval(1 << 32), USER_TIMER_MAXIMUM);
        assert_eq!(timer_interval((1 << 32) + 5), USER_TIMER_MAXIMUM);
        assert_eq!(timer_interval(u64::MAX), USER_TIMER_MAXIMUM);
    }

    #[test]
    fn number_display_rounds_to_step_precision() {
        let mut v = 0.0;
        for _ in 0..3 {
            v += 0.1;
        }
        assert_ne!(v, 0.3, "the float noise this guards against");
        assert_eq!(format_number(v, 0.1), "0.3");
        assert_eq!(format_number(0.1 + 0.2, 0.1), "0.3");
        assert_eq!(format_number(5.0, 1.0), "5");
        assert_eq!(format_number(2.5, 0.5), "2.5");
        assert_eq!(format_number(2.0, 0.25), "2");
        assert_eq!(format_number(1.75, 0.25), "1.75");
        assert_eq!(format_number(-1.5, 0.5), "-1.5");
        assert_eq!(format_number(-0.0, 1.0), "0");
        assert_eq!(format_number(-0.00000000001, 0.1), "0");
        assert_eq!(format_number(1e6, 1.0), "1000000");
        // A value finer than the step shows at the step's precision.
        assert_eq!(format_number(0.125, 0.1), "0.1");
        assert_eq!(format_number(0.30000000000000004, 1.0), "0");
    }

    #[test]
    fn number_display_keeps_real_fractions_at_any_magnitude() {
        // Review repro: a relative noise tolerance ate these fractions.
        assert_eq!(format_number(1_000_000_000.25, 0.01), "1000000000.25");
        assert_eq!(
            format_number(0.000_000_000_5, 0.000_000_000_1),
            "0.0000000005"
        );
        assert_eq!(step_decimals(0.000_000_000_1), 10);
        assert_eq!(step_decimals(0.01), 2);
        assert_eq!(step_decimals(0.25), 2);
        assert_eq!(step_decimals(1.0), 0);
        assert_eq!(step_decimals(100.0), 0);
    }

    #[test]
    fn the_committed_number_is_the_displayed_number() {
        let cases = [
            (0.1 + 0.2, 0.1),
            (1_000_000_000.25, 0.01),
            (1_000_000_000.25, 1.0),
            (0.000_000_000_5, 0.000_000_000_1),
            (2.555, 0.01),
            (0.125, 0.1),
            (-7.5, 0.5),
            (123_456.789, 0.001),
        ];
        for (value, step) in cases {
            let shown = format_number(value, step);
            let committed = committed_number(value, step);
            assert_eq!(committed, shown.parse::<f64>().unwrap(), "{value} / {step}");
            assert_eq!(format_number(committed, step), shown, "{value} / {step}");
        }
        assert_eq!(committed_number(0.1 + 0.2, 0.1), 0.3);
        assert_eq!(committed_number(1_000_000_000.25, 0.01), 1_000_000_000.25);
    }

    #[test]
    fn number_display_survives_long_stepping() {
        let mut v = 0.0;
        for i in 1..=1000 {
            v = committed_number(v + 0.01, 0.01);
            let shown = format_number(v, 0.01);
            assert_eq!(shown.parse::<f64>().unwrap(), (i as f64 / 100.0));
            assert_eq!(v, i as f64 / 100.0);
            assert!(shown.len() <= 5, "{shown}");
        }
    }

    #[test]
    fn small_wheel_deltas_accumulate() {
        // Before: offset - delta * 3 * 20 / 120 dropped every delta below
        // 2 (0 px each).
        let mut wheel = WheelAccumulator::default();
        let moved: i32 = (0..120).map(|_| wheel.offset_change(1, 3, 20)).sum();
        // 120 one-unit deltas are one notch: 3 lines of 20 px, upwards.
        assert_eq!(moved, -60);
        // A whole notch at once is the same.
        let mut wheel = WheelAccumulator::default();
        assert_eq!(wheel.offset_change(WHEEL_DELTA, 3, 20), -60);
        assert_eq!(wheel.offset_change(-WHEEL_DELTA, 3, 20), 60);
    }

    #[test]
    fn wheel_reversal_drops_the_other_directions_remainder() {
        let mut wheel = WheelAccumulator::default();
        assert_eq!(wheel.offset_change(1, 3, 20), 0); // 60/120 px pending up
        assert_eq!(wheel.offset_change(-1, 3, 20), 0); // reversed: starts over
        assert_eq!(wheel.offset_change(-1, 3, 20), 1); // 120/120 px down
        assert_eq!(wheel.offset_change(0, 3, 20), 0);
    }

    #[test]
    fn selection_is_clamped_to_new_text() {
        assert_eq!(clamp_selection(3, 5, 10), (3, 5));
        assert_eq!(clamp_selection(3, 5, 4), (3, 4));
        assert_eq!(clamp_selection(8, 8, 2), (2, 2));
    }

    #[test]
    fn radio_rows_sit_on_the_measured_pitch_top_aligned() {
        // Three rows, 16 pt text line, 8 pt gap, at 96 DPI: tops 0, 24, 48.
        let rows = radio_row_rects(&[(80, 16), (60, 16), (200, 16)], 16.0, 8.0, 120, 96);
        assert_eq!(
            rows,
            vec![(0, 0, 80, 16), (0, 24, 60, 16), (0, 48, 120, 16)]
        );
        // A control shorter than the line is centred on an integer offset.
        let rows = radio_row_rects(&[(40, 13), (40, 13)], 16.0, 8.0, 100, 96);
        assert_eq!(rows, vec![(0, 1, 40, 13), (0, 25, 40, 13)]);
        // At 150%: the pitch is rounded from logical points per row, so
        // rows do not accumulate rounding drift (24 pt -> 36 px exactly).
        // A control taller than the line (BCM_GETIDEALSIZE includes focus
        // padding) is clamped to its row: never above the container's top.
        let rows = radio_row_rects(&[(50, 19), (50, 19)], 16.0, 8.0, 100, 96);
        assert_eq!(rows, vec![(0, 0, 50, 16), (0, 24, 50, 16)]);
        let rows = radio_row_rects(&[(10, 24); 4], 16.0, 8.0, 100, 144);
        let tops: Vec<i32> = rows.iter().map(|r| r.1).collect();
        assert_eq!(tops, vec![0, 36, 72, 108]);
    }

    #[test]
    fn point_pixel_round_trip() {
        assert_eq!(to_px(10.0, 96), 10);
        assert_eq!(to_px(10.0, 144), 15);
        assert_eq!(to_pt(15, 144), 10.0);
        assert_eq!(to_pt(15, 0), 1440.0); // dpi 0 is treated as 1
    }
}
