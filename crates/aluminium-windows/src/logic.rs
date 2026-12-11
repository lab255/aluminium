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

/// Decimal places in `x`'s shortest round-trip decimal representation
/// (what `Display` prints, never in exponent form): `1` → 0, `0.25` → 2,
/// `1e-10` → 10, `0.1 + 0.2` → 17. Exact: no tolerance.
fn decimals(x: f64) -> usize {
    if !x.is_finite() {
        return 0;
    }
    let text = x.abs().to_string();
    text.split_once('.')
        .map_or(0, |(_, fraction)| fraction.len())
}

/// A `NumberInput` value range-clamped as the reference backend does
/// (`f64::clamp` in `headless.rs`); a range with `max <= min` pins the value
/// to `min` instead of panicking.
pub(crate) fn clamp_range(value: f64, min: f64, max: f64) -> f64 {
    if max > min {
        value.max(min).min(max)
    } else {
        min
    }
}

/// Display text for a `NumberInput` value, per the contract: a plain
/// decimal without trailing zeros (`5`, `2.5`). This is `f64`'s shortest
/// round-trip `Display` (no exponent form), so the text parses back to
/// exactly the stored value: what is shown is what a commit keeps. Only
/// negative zero is normalised (`0`).
pub(crate) fn format_number(value: f64) -> String {
    if value == 0.0 {
        return "0".into();
    }
    value.to_string()
}

/// The value a typed `NumberInput` commit stores and emits: clamped to the
/// range, exactly as the reference backend's `commit_number`, and never
/// rounded to the step grid (a typed 2.555 with step 0.01 stays 2.555; a
/// bound of 0.25 with step 1 stays 0.25).
pub(crate) fn commit_number(value: f64, min: f64, max: f64) -> f64 {
    clamp_range(value, min, max)
}

/// The value an arrow click (`delta` steps) moves a `NumberInput` to: the
/// reference backend's `spin` — `value + delta × step`, clamped to the
/// range — minus binary floating-point stepping noise. The sum is rounded
/// to the most decimals either operand has, which is exactly the decimal
/// sum (0.2 + 0.1 gives 0.3, not 0.30000000000000004); it never moves a
/// value onto the step grid (0.25 + 1 is 1.25, then clamped).
pub(crate) fn step_number(value: f64, step: f64, delta: i32, min: f64, max: f64) -> f64 {
    let raw = value + f64::from(delta) * step;
    let digits = decimals(value).max(decimals(step));
    let denoised = if raw.is_finite() {
        format!("{raw:.digits$}").parse().unwrap_or(raw)
    } else {
        raw
    };
    clamp_range(denoised, min, max)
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

/// `NumberInput` cases shared by the reference-backend comparisons here and
/// in the native tests: a typed value, the range and the step.
#[cfg(test)]
pub(crate) const NUMBER_CASES: [(f64, f64, f64, f64); 10] = [
    (0.25, 0.25, 0.75, 1.0),
    (0.75, 0.25, 0.75, 1.0),
    (0.5, 0.25, 0.75, 1.0),
    (1_000_000_000.25, 0.0, 2e9, 1.0),
    (0.2, 0.0, 10.0, 0.1),
    (0.000_000_000_5, 0.0, 1.0, 0.000_000_000_1),
    (2.555, 0.0, 10.0, 0.01),
    (-3.0, -5.0, 5.0, 2.5),
    (12.0, 0.0, 10.0, 1.0),
    (-1.0, 0.0, 10.0, 0.5),
];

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
    fn number_display_is_the_plain_shortest_decimal() {
        assert_eq!(format_number(5.0), "5");
        assert_eq!(format_number(2.5), "2.5");
        assert_eq!(format_number(-1.5), "-1.5");
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(format_number(1e6), "1000000");
        assert_eq!(format_number(1_000_000_000.25), "1000000000.25");
        assert_eq!(format_number(0.000_000_000_5), "0.0000000005");
        assert_eq!(format_number(0.25), "0.25");
        // What is shown parses back to exactly the stored value.
        for v in [0.1 + 0.2, 2.555, 1e-300, 123_456.789, -7.5e-5, 1e21] {
            assert_eq!(format_number(v).parse::<f64>().unwrap(), v, "{v}");
        }
    }

    #[test]
    fn number_steps_drop_only_floating_point_noise() {
        let mut v = 0.0;
        for i in 1..=1000 {
            v = step_number(v, 0.01, 1, 0.0, 100.0);
            assert_eq!(v, f64::from(i) / 100.0);
            assert!(format_number(v).len() <= 5, "{v}");
        }
        assert_eq!(step_number(0.2, 0.1, 1, 0.0, 1.0), 0.3);
        assert_eq!(step_number(0.0, 0.1, 3, 0.0, 1.0), 0.3);
        // Never onto the step grid; bounds are kept as they are.
        assert_eq!(step_number(0.25, 1.0, 1, 0.0, 10.0), 1.25);
        assert_eq!(step_number(0.25, 1.0, 1, 0.25, 0.75), 0.75);
        assert_eq!(step_number(0.75, 1.0, -1, 0.25, 0.75), 0.25);
        assert_eq!(step_number(2.555, 0.01, 1, 0.0, 10.0), 2.565);
        assert_eq!(
            step_number(1_000_000_000.25, 1.0, 1, 0.0, 2e9),
            1_000_000_001.25
        );
        assert_eq!(step_number(5e-10, 1e-10, 1, 0.0, 1.0), 6e-10);
    }

    /// The same commit and arrow clicks on the reference backend
    /// (`HeadlessUi`) and through this backend's logic: commits are equal,
    /// steps equal up to the stepping noise only the reference keeps.
    #[test]
    fn number_commits_and_steps_match_the_reference_backend() {
        use aluminium_core::headless::HeadlessUi;
        use aluminium_core::prelude::*;
        use aluminium_core::protocol::WidgetKind;

        let app = App::new().window(Window::new("Numbers", || {
            Column::new()
                .children(
                    NUMBER_CASES
                        .iter()
                        .map(|&(_, min, max, step)| NumberInput::new(min, max).step(step).into()),
                )
                .into()
        }));
        let mut ui = HeadlessUi::new(app);
        let mut ids: Vec<_> = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::NumberInput)
            .map(|(id, _)| *id)
            .collect();
        ids.sort();
        let close = |ours: f64, reference: f64| {
            ours == reference || (ours - reference).abs() <= 1e-12 * reference.abs().max(1.0)
        };
        for (&(typed, min, max, step), id) in NUMBER_CASES.iter().zip(ids) {
            ui.commit_number(id, typed);
            let reference = ui.widget(id).value;
            let ours = commit_number(typed, min, max);
            assert_eq!(ours, reference, "commit {typed} in [{min}, {max}]");
            assert_eq!(format_number(ours).parse::<f64>().unwrap(), ours);
            for up in [true, true, false, false, false] {
                let before = ui.widget(id).value;
                ui.spin(id, up);
                let reference = ui.widget(id).value;
                let ours = step_number(before, step, if up { 1 } else { -1 }, min, max);
                assert!(
                    close(ours, reference),
                    "step {} from {before} (step {step}, [{min}, {max}]): {ours} vs {reference}",
                    if up { "up" } else { "down" }
                );
                // Continue from our value, as this backend would.
                if ours != reference {
                    ui.commit_number(id, ours);
                }
            }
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
