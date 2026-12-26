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

/// Which of those have it outside, where there is room: checkboxes,
/// switches and radio groups. A single surface with the role of a radio
/// button is a tab, or a colour to pick: those stand side by side, and keep
/// their ring in their own frame.
pub fn rings_outside(role: Option<AccessibilityRole>) -> bool {
    rings_its_parts(role) && role != Some(AccessibilityRole::RadioButton)
}

/// The air between what a checkbox, switch or radio group paints and its
/// focus ring, in points, where there is room for it ([`ring_frame`]). A
/// theme's keyline lies in it.
pub const RING_AIR: f32 = 2.0;

fn edges(r: Rect) -> [f32; 4] {
    [r.x, r.y, r.x + r.width, r.y + r.height]
}

/// The outer edge of the focus ring of a control that has it outside its
/// parts ([`rings_outside`]). `frame` is the control's own, `painted` is
/// round everything it shows, and `room` is what all the clips it is in
/// leave: all three in the same coordinates.
///
/// Each side by itself lies [`RING_AIR`] and the ring's width outside
/// `painted`, or as far out as `room` goes. It never comes further in than
/// the ring of a control that has no room at all: round `painted` with the
/// ring's own [`depth`](FocusRingBands::depth), as far as `frame` has it, so
/// that it lies on the control's edge at worst. Where `room` ends further in
/// than that, the control itself is cut there (it is half scrolled away),
/// and the ring is cut with it.
///
/// Draw [`FocusRingBands::within`] in the result, cut to `room`.
/// [`UiCore::focus_ring`](crate::UiCore::focus_ring) finds all of this.
pub fn ring_frame(frame: Rect, painted: Rect, room: Rect, bands: &FocusRingBands) -> Rect {
    let (own, whole, room) = (edges(painted), edges(frame), edges(room));
    let (air, depth) = (RING_AIR + bands.ring.width(), bands.depth());
    let near = |i: usize| {
        let inmost = (own[i] - depth).max(whole[i]).min(own[i]);
        (own[i] - air).max(room[i]).min(inmost)
    };
    let far = |i: usize| {
        let inmost = (own[i] + depth).min(whole[i]).max(own[i]);
        (own[i] + air).min(room[i]).max(inmost)
    };
    let (left, top, right, bottom) = (near(0), near(1), far(2), far(3));
    Rect::new(left, top, right - left, bottom - top)
}

/// The corners of [`ring_frame`]'s result `ring`: `radii`, those of
/// `painted`, as they are where a side of the ring lies on it, and with the
/// same centres where both sides lie outside.
pub fn ring_corners(ring: Rect, painted: Rect, radii: CornerRadii) -> CornerRadii {
    let (ring_at, own) = (edges(ring), edges(painted));
    let out = |across: usize, down: usize| {
        let by = |i: usize| (ring_at[i] - own[i]).abs();
        by(across).min(by(down))
    };
    let grown = |r: f32, by: f32| if r > 0.0 { r + by } else { 0.0 };
    let r = radii.fitted(painted.width, painted.height);
    CornerRadii::new(
        grown(r.top_left, out(0, 1)),
        grown(r.top_right, out(2, 1)),
        grown(r.bottom_right, out(2, 3)),
        grown(r.bottom_left, out(0, 3)),
    )
    .fitted(ring.width, ring.height)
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

    /// A checkbox 48 points wide and 20 high in a 360-point shell: its box
    /// starts at the shell's edge.
    #[test]
    fn a_ring_lies_outside_as_far_as_there_is_room() {
        let frame = Rect::new(0.0, 0.0, 360.0, 34.0);
        let painted = Rect::new(0.0, 7.0, 48.0, 20.0);
        let sides = |theme: &Theme, room: [f32; 4]| {
            let [l, t, r, b] = room;
            let bands = FocusRingBands::within(&theme.metrics);
            edges(ring_frame(
                frame,
                painted,
                Rect::new(l, t, r - l, b - t),
                &bands,
            ))
        };
        let (gnome, fluent) = (Theme::adwaita(), Theme::fluent());
        // Open space: 2 of air and 2 of ring.
        let open = [-100.0, -100.0, 900.0, 900.0];
        for theme in [&gnome, &fluent] {
            assert_eq!(sides(theme, open), [-4.0, 3.0, 52.0, 31.0]);
        }
        // A clip at the shell's edge, and one a point beside it: that side
        // alone moves.
        for (left, ring) in [(0.0, 0.0), (-1.0, -1.0), (-3.0, -3.0), (-4.0, -4.0)] {
            let room = [left, -100.0, 900.0, 900.0];
            assert_eq!(sides(&gnome, room), [ring, 3.0, 52.0, 31.0]);
        }
        // No room anywhere: round what is painted, by the ring's depth,
        // inside the shell.
        let none = [0.0, 7.0, 48.0, 27.0];
        assert_eq!(sides(&gnome, none), [0.0, 5.0, 50.0, 29.0]);
        assert_eq!(sides(&fluent, none), [0.0, 4.0, 51.0, 30.0]);
        // Half scrolled away: cut with the control, not drawn round the rest.
        let half = [-100.0, 17.0, 900.0, 900.0];
        assert_eq!(sides(&gnome, half), [-4.0, 5.0, 52.0, 31.0]);
    }

    #[test]
    fn a_rings_corners_share_the_controls_centres_where_it_lies_outside() {
        let painted = Rect::new(0.0, 0.0, 48.0, 40.0);
        let radii = CornerRadii::all(4.0);
        let open = Rect::new(-4.0, -4.0, 56.0, 48.0);
        assert_eq!(ring_corners(open, painted, radii), CornerRadii::all(8.0));
        let at_the_left = Rect::new(0.0, -4.0, 52.0, 48.0);
        assert_eq!(
            ring_corners(at_the_left, painted, radii),
            CornerRadii::new(4.0, 8.0, 8.0, 4.0)
        );
        let square = CornerRadii::all(0.0);
        assert_eq!(ring_corners(open, painted, square), square);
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
