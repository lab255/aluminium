//! Where the parts drawn on and round a control go: the bands of its focus
//! ring, the radius of a corner inside or outside another, how far a shadow
//! reaches, and which row a list's focus shows on. One set of answers for
//! the core's controls and every backend
//! (`docs/design/POLISH_CONTRACT.md`). Pure functions, in logical points.

use super::tokens::{FocusRingStyle, ThemeMetrics};
use crate::protocol::{AccessibilityRole, CornerRadii, Rect, Shadow};
use crate::style::Edges;

/// A band along a control's edge, by its depth in from the edge: 0 is the
/// edge, and a negative depth is outside it.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Band {
    /// The depth of its outer side, the smaller one.
    pub outer: f32,
    /// The depth of its inner side.
    pub inner: f32,
}

impl Band {
    pub const fn new(outer: f32, inner: f32) -> Self {
        Self { outer, inner }
    }

    /// How thick the band is: the width to stroke [`centreline`](Self::centreline) with.
    pub fn width(&self) -> f32 {
        self.inner - self.outer
    }

    /// The outline to stroke for this band round a box: `frame` with
    /// corners `radii`. The stroke's corners share their centres with the
    /// box's, and a square corner stays square. In a box smaller than the
    /// band is deep, the line is in the middle of it.
    pub fn centreline(&self, frame: Rect, radii: CornerRadii) -> (Rect, CornerRadii) {
        let depth = (self.outer + self.inner) / 2.0;
        let fitted = radii.fitted(frame.width, frame.height);
        // Outwards a box always has room; inwards the line stops at its
        // middle, so that a small one's stays in it.
        let across = depth.min(frame.width.max(0.0) / 2.0);
        let down = depth.min(frame.height.max(0.0) / 2.0);
        let line = Rect::new(
            frame.x + across,
            frame.y + down,
            (frame.width - 2.0 * across).max(0.0),
            (frame.height - 2.0 * down).max(0.0),
        );
        (line, fitted.inset(depth).fitted(line.width, line.height))
    }

    fn deeper(self, by: f32) -> Self {
        Self::new(self.outer + by, self.inner + by)
    }
}

/// A theme's focus ring: the ring in the focus colour, and the keyline
/// inside it that keeps it readable on any fill. Nothing but the ring is
/// painted down to its [`depth`](Self::depth).
#[derive(Clone, Copy, PartialEq, Debug)]
#[non_exhaustive]
pub struct FocusRingBands {
    pub ring: Band,
    pub keyline: Option<Band>,
}

impl FocusRingBands {
    /// The ring as the theme gives it, which may lie outside the control.
    pub fn authored(metrics: &ThemeMetrics) -> Self {
        let (width, offset) = (metrics.focus_ring_width, metrics.focus_ring_offset);
        match metrics.focus_ring_style {
            FocusRingStyle::Inset => Self {
                ring: Band::new(0.0, width),
                keyline: None,
            },
            style => Self {
                ring: Band::new(-offset - width, -offset),
                keyline: (style == FocusRingStyle::TwoTone)
                    .then(|| Band::new(-offset, -offset + metrics.border_width)),
            },
        }
    }

    /// The ring as it is drawn: [`authored`](Self::authored), moved in as
    /// far as it needs to lie inside the control's frame, where neither a
    /// neighbour nor a scroll view's edge can cut it.
    pub fn within(metrics: &ThemeMetrics) -> Self {
        let authored = Self::authored(metrics);
        let by = authored.reach();
        Self {
            ring: authored.ring.deeper(by),
            keyline: authored.keyline.map(|k| k.deeper(by)),
        }
    }

    /// How far in from the control's edge the ring and its keyline reach.
    /// What a control paints at its edge (a selection marker) starts here.
    pub fn depth(&self) -> f32 {
        let inner = |b: Band| b.inner;
        inner(self.ring)
            .max(self.keyline.map_or(0.0, inner))
            .max(0.0)
    }

    /// How far outside the control's edge they reach.
    pub fn reach(&self) -> f32 {
        let outer = |b: Band| -b.outer;
        outer(self.ring)
            .max(self.keyline.map_or(0.0, outer))
            .max(0.0)
    }
}

impl CornerRadii {
    fn map(self, f: impl Fn(f32) -> f32) -> Self {
        Self::new(
            f(self.top_left),
            f(self.top_right),
            f(self.bottom_right),
            f(self.bottom_left),
        )
    }

    /// The radii a `width` × `height` box is drawn with, as CSS has it:
    /// where two on one side add up to more than the side, all four shrink
    /// by the same factor. So a radius of 999, or an infinite one, is a
    /// capsule's. A negative radius counts as 0.
    pub fn fitted(self, width: f32, height: f32) -> Self {
        // The sums are `f64`'s: two of the largest `f32` have none.
        let r = self.map(|r| match r.is_nan() {
            true => 0.0,
            false => r.clamp(0.0, f32::MAX),
        });
        let sides = [
            (r.top_left, r.top_right, width),
            (r.top_right, r.bottom_right, height),
            (r.bottom_right, r.bottom_left, width),
            (r.bottom_left, r.top_left, height),
        ];
        let factor = sides
            .into_iter()
            .map(|(a, b, side)| (f64::from(a) + f64::from(b), f64::from(side.max(0.0))))
            .filter(|(sum, side)| sum > side)
            .map(|(sum, side)| side / sum)
            .fold(1.0, f64::min);
        r.map(|r| (f64::from(r) * factor) as f32)
    }

    /// The radii of a box `by` points inside one with these: the same
    /// centres, so the band between them is as wide round the corner as
    /// beside it. Take them of the [`fitted`](Self::fitted) radii. A
    /// negative `by` goes outwards, where a square corner stays square.
    pub fn inset(self, by: f32) -> Self {
        self.map(|r| if r > 0.0 { (r - by).max(0.0) } else { 0.0 })
    }

    /// The radii of a box `by` points outside one with these.
    pub fn outset(self, by: f32) -> Self {
        self.inset(-by)
    }
}

impl Shadow {
    /// How far the shadow paints outside its surface, on each side. It is
    /// painted by the surface's parent, below the surface, and only a
    /// scroll view, a surface that clips its content or the window cuts it.
    pub fn reach(&self) -> Edges {
        Edges {
            left: (self.blur - self.offset_x).max(0.0),
            top: (self.blur - self.offset_y).max(0.0),
            right: (self.blur + self.offset_x).max(0.0),
            bottom: (self.blur + self.offset_y).max(0.0),
        }
    }
}

/// A row of a list that has the keyboard focus, for [`focused_row`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FocusRow<T> {
    pub row: T,
    pub selected: bool,
    pub enabled: bool,
    /// Whether all of the row can be seen: no scroll view or window cuts
    /// any of it.
    pub whole: bool,
}

/// The row a focused list shows its focus ring on. A list takes the focus
/// as one control and its rows never do: its ring is round the selected
/// row when that is the only one, enabled, and all of it can be seen.
/// `None` is round the list itself, following its corners, so the focus
/// always shows, once: with no row selected, with several (nothing says yet
/// which one the keyboard moves from), or with the row scrolled away.
pub fn focused_row<T>(rows: impl IntoIterator<Item = FocusRow<T>>) -> Option<T> {
    let mut selected = rows.into_iter().filter(|r| r.selected && r.enabled);
    let only = selected.next()?;
    (selected.next().is_none() && only.whole).then_some(only.row)
}

/// Whether a focused surface with accessibility role `role` that paints
/// nothing itself has its ring round its parts ([`ring_frame`]): a checkbox,
/// switch or radio button stretched over a wide column is still only its
/// mark and its label. Any other surface that paints nothing (a borderless
/// button, a day in a calendar, a list) is as large as its frame.
pub fn rings_its_parts(role: Option<AccessibilityRole>) -> bool {
    use AccessibilityRole as R;
    matches!(
        role,
        Some(R::Checkbox | R::Switch | R::RadioButton | R::RadioGroup)
    )
}

/// What a backend that draws the focus ring itself draws it round: what the
/// control paints, not the empty width beside it. `frame` is the focused
/// surface's. `paints` says whether the ring is round all of it: it shows a
/// background or a border of its own, or its role is not one of
/// [`rings_its_parts`]. Otherwise the ring is round `parts`, the frames of
/// the visible labels, shapes and painting surfaces inside it, in `frame`'s
/// coordinates, with `depth` ([`FocusRingBands::depth`]) of room for the
/// ring outside them, as far as `frame` has it. With no part that has a
/// size, it is `frame`.
///
/// The ring's corners are the surface's own where `paints`, and the theme's
/// `RadiusSmall` where not.
pub fn ring_frame(
    frame: Rect,
    paints: bool,
    parts: impl IntoIterator<Item = Rect>,
    depth: f32,
) -> Rect {
    if paints {
        return frame;
    }
    let edges = |r: Rect| (r.x, r.y, r.x + r.width, r.y + r.height);
    let all = parts
        .into_iter()
        .filter(|r| r.width > 0.0 && r.height > 0.0)
        .map(edges)
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)));
    let Some((left, top, right, bottom)) = all else {
        return frame;
    };
    let whole = edges(frame);
    let (left, top) = ((left - depth).max(whole.0), (top - depth).max(whole.1));
    let (right, bottom) = ((right + depth).min(whole.2), (bottom + depth).min(whole.3));
    match right > left && bottom > top {
        true => Rect::new(left, top, right - left, bottom - top),
        // Every part lies outside: nothing of the control is seen there.
        false => frame,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    /// The three platforms' rings, by hand: (theme, ring, keyline, depth).
    #[test]
    fn the_presets_rings_lie_inside_the_control() {
        for (theme, ring, keyline, depth) in [
            (Theme::macos(), (0.0, 3.0), None, 3.0),
            (Theme::adwaita(), (0.0, 2.0), None, 2.0),
            (Theme::fluent(), (0.0, 2.0), Some((2.0, 3.0)), 3.0),
        ] {
            let bands = FocusRingBands::within(&theme.metrics);
            let band = |(outer, inner)| Band::new(outer, inner);
            assert_eq!(bands.ring, band(ring), "{}", theme.name);
            assert_eq!(bands.keyline, keyline.map(band), "{}", theme.name);
            assert_eq!(bands.depth(), depth, "{}", theme.name);
            assert_eq!(bands.reach(), 0.0, "{}", theme.name);
        }
    }

    #[test]
    fn an_authored_ring_keeps_its_offset() {
        // Fluent: 2 wide, a point off the edge, its keyline in that point.
        let bands = FocusRingBands::authored(&Theme::fluent().metrics);
        assert_eq!(bands.ring, Band::new(-3.0, -1.0));
        assert_eq!(bands.keyline, Some(Band::new(-1.0, 0.0)));
        assert_eq!((bands.reach(), bands.depth()), (3.0, 0.0));
        // Adwaita's is inside already.
        let metrics = Theme::adwaita().metrics;
        assert_eq!(
            FocusRingBands::authored(&metrics),
            FocusRingBands::within(&metrics)
        );
        // An inset ring ignores the offset.
        let mut metrics = Theme::fluent().metrics;
        metrics.focus_ring_style = FocusRingStyle::Inset;
        assert_eq!(FocusRingBands::authored(&metrics).ring, Band::new(0.0, 2.0));
        // One further in stays there.
        metrics.focus_ring_style = FocusRingStyle::Outline;
        metrics.focus_ring_offset = -5.0;
        assert_eq!(FocusRingBands::within(&metrics).ring, Band::new(3.0, 5.0));
    }

    #[test]
    fn a_bands_centreline_shares_the_boxs_centres() {
        let frame = Rect::new(10.0, 20.0, 100.0, 40.0);
        let (line, radii) = Band::new(0.0, 2.0).centreline(frame, CornerRadii::all(6.0));
        assert_eq!(line, Rect::new(11.0, 21.0, 98.0, 38.0));
        assert_eq!(radii, CornerRadii::all(5.0));
        // Outside, a square corner stays square; a capsule stays one.
        let corners = CornerRadii::new(0.0, 6.0, 0.0, 6.0);
        let (line, radii) = Band::new(-3.0, -1.0).centreline(frame, corners);
        assert_eq!(line, Rect::new(8.0, 18.0, 104.0, 44.0));
        assert_eq!(radii, CornerRadii::new(0.0, 8.0, 0.0, 8.0));
        let (_, radii) = Band::new(0.0, 2.0).centreline(frame, CornerRadii::all(999.0));
        assert_eq!(radii, CornerRadii::all(19.0));
    }

    /// A box smaller than its ring is deep: the line stays in the box.
    #[test]
    fn a_tiny_boxs_ring_stays_in_it() {
        let keyline = Band::new(2.0, 3.0);
        for (width, height) in [(1.0, 1.0), (0.0, 0.0), (4.0, 100.0), (100.0, 1.0)] {
            let frame = Rect::new(10.0, 20.0, width, height);
            let (line, radii) = keyline.centreline(frame, CornerRadii::all(4.0));
            assert!(
                line.x >= 10.0
                    && line.y >= 20.0
                    && line.x + line.width <= 10.0 + width
                    && line.y + line.height <= 20.0 + height,
                "{line:?} in {frame:?}"
            );
            assert_eq!(radii, radii.fitted(line.width, line.height));
        }
        let (line, _) = keyline.centreline(Rect::new(0.0, 0.0, 1.0, 1.0), CornerRadii::all(0.0));
        assert_eq!(line, Rect::new(0.5, 0.5, 0.0, 0.0), "its middle");
    }

    #[test]
    fn radii_fit_their_box() {
        let all = CornerRadii::all;
        assert_eq!(all(999.0).fitted(120.0, 39.0), all(19.5));
        assert_eq!(all(6.0).fitted(120.0, 39.0), all(6.0));
        // 30 + 10 on a side of 20: every corner halves.
        assert_eq!(
            CornerRadii::new(30.0, 10.0, 0.0, 0.0).fitted(20.0, 100.0),
            CornerRadii::new(15.0, 5.0, 0.0, 0.0)
        );
        let odd = CornerRadii::new(f32::NAN, -4.0, f32::INFINITY, 4.0).fitted(20.0, 20.0);
        assert_eq!(
            (odd.top_left, odd.top_right, odd.bottom_right),
            (0.0, 0.0, 20.0)
        );
        assert!(odd.bottom_left < 1e-30, "nothing left beside a capsule's");
        assert_eq!(all(f32::MAX).fitted(120.0, 39.0), all(19.5), "no overflow");
        assert_eq!(all(f32::INFINITY).fitted(120.0, 39.0), all(19.5));
        assert_eq!(all(8.0).fitted(0.0, 10.0), all(0.0));
    }

    #[test]
    fn an_inner_radius_is_the_outer_less_the_inset() {
        let all = CornerRadii::all;
        assert_eq!(all(19.5).inset(2.0), all(17.5));
        assert_eq!(all(4.0).inset(6.0), all(0.0));
        assert_eq!(
            CornerRadii::new(0.0, 4.0, 0.0, 4.0).outset(2.0),
            CornerRadii::new(0.0, 6.0, 0.0, 6.0)
        );
    }

    #[test]
    fn a_shadow_reaches_past_its_surface_by_its_blur_and_offset() {
        let black = crate::protocol::Rgba::rgb(0, 0, 0);
        let edges = |left, top, right, bottom| Edges {
            left,
            top,
            right,
            bottom,
        };
        assert_eq!(
            Shadow::new(black, 0.0, 2.0, 8.0).reach(),
            edges(8.0, 6.0, 8.0, 10.0)
        );
        assert_eq!(
            Shadow::new(black, -3.0, 5.0, 0.0).reach(),
            edges(3.0, 0.0, 0.0, 5.0)
        );
    }

    #[test]
    fn a_ring_is_round_what_the_control_paints() {
        let frame = Rect::new(10.0, 20.0, 360.0, 34.0);
        let (mark, label) = (
            Rect::new(10.0, 27.0, 20.0, 20.0),
            Rect::new(38.0, 28.0, 30.0, 18.0),
        );
        // Room for the ring above, below and after; the frame ends before.
        assert_eq!(
            ring_frame(frame, false, [mark, label], 2.0),
            Rect::new(10.0, 25.0, 60.0, 24.0)
        );
        assert_eq!(ring_frame(frame, true, [mark, label], 2.0), frame);
        assert_eq!(ring_frame(frame, false, [], 2.0), frame);
        // An empty label counts for nothing, wherever it is.
        let empty = Rect::new(300.0, 28.0, 0.0, 18.0);
        assert_eq!(
            ring_frame(frame, false, [mark, empty], 2.0),
            Rect::new(10.0, 25.0, 22.0, 24.0)
        );
        // Never past the frame, and never nothing.
        let wide = Rect::new(0.0, 0.0, 900.0, 900.0);
        assert_eq!(ring_frame(frame, false, [wide], 2.0), frame);
        let away = Rect::new(500.0, 27.0, 20.0, 20.0);
        assert_eq!(ring_frame(frame, false, [away], 2.0), frame);
    }

    #[test]
    fn a_lists_focus_shows_on_its_one_selected_row_or_on_the_list() {
        let row = |row: u8, selected, enabled, whole| FocusRow {
            row,
            selected,
            enabled,
            whole,
        };
        let (plain, on) = (row(0, false, true, true), row(1, true, true, true));
        assert_eq!(focused_row([plain, on]), Some(1));
        assert_eq!(focused_row([plain]), None);
        assert_eq!(focused_row([on, plain, row(2, true, true, true)]), None);
        assert_eq!(focused_row([plain, row(1, true, true, false)]), None);
        assert_eq!(focused_row([plain, row(1, true, false, true)]), None);
        // A selected row that is disabled does not count against another.
        assert_eq!(focused_row([on, row(2, true, false, true)]), Some(1));
    }
}
