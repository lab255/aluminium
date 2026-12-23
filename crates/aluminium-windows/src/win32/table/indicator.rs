//! Fluent's scroll indicator for a view that draws its own content: the
//! table (W6-F) and, unchanged, the terminal cell grid (W6-J)
//! (`WAVE6.md` §3.4, "Scrolling").
//!
//! A thin rounded bar drawn by the view over its content, along an edge,
//! that widens while the pointer is near it or drags it, and the wheel
//! and touchpad deltas that scroll the view, to the pixel. This module is
//! the logic, without the `windows` crate, so it is tested on every host:
//! where the bar is, what the pointer does to it, how far a wheel notch
//! goes. The view paints the bar it returns
//! (`win32::table::paint::indicator_mark`) and scrolls by what it answers.
//!
//! How a view uses it:
//!
//! * keep one [`ScrollIndicator`] per axis and one [`Wheel`];
//! * paint [`ScrollIndicator::thumb`] for the view's [`Extent`] and
//!   [`Track`], last, over the content;
//! * pass pointer moves, presses, drags and releases in the view's client
//!   pixels; a press or drag that returns an offset scrolls the view
//!   there; a move that returns `true` needs a repaint;
//! * add each `WM_MOUSEWHEEL` delta to [`Wheel::scroll`] and scroll by the
//!   whole pixels it returns.
//!
//! The sizes are the overlay scroll bar's (`overlay_scroll.rs`), so a
//! drawn view and a `Scroll` look alike: 3 points at rest, 6 near the
//! pointer, 2 points from the edge, never shorter than 24 points.
//! Everything else here is in device pixels, `f64`.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

/// Widths in points: at rest, and near the pointer or dragged.
pub(crate) const THIN: f64 = 3.0;
pub(crate) const WIDE: f64 = 6.0;
/// The gap to the view's edge and to the track's ends, points.
pub(crate) const INSET: f64 = 2.0;
/// The shortest bar, points.
pub(crate) const MIN_LENGTH: f64 = 24.0;
/// How near the edge the pointer widens the bar, points: the wide bar and
/// its inset, with a little to spare.
pub(crate) const HOT_ZONE: f64 = 12.0;

/// Which way the view scrolls.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Axis {
    /// Up and down; the bar is at the trailing edge.
    Vertical,
    /// Sideways; the bar is at the bottom edge.
    Horizontal,
}

/// Where the view is scrolled, in its own units (points, rows or lines):
/// the first visible, how many are visible, how many there are.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct Extent {
    pub(crate) offset: f64,
    pub(crate) visible: f64,
    pub(crate) total: f64,
}

impl Extent {
    pub(crate) fn overflows(self) -> bool {
        self.visible > 0.0 && self.total > self.visible
    }

    /// The furthest offset.
    pub(crate) fn range(self) -> f64 {
        (self.total - self.visible).max(0.0)
    }
}

/// The rectangle the bar runs along, in the view's client pixels: the
/// part of the view that scrolls (a table's rows, below its header).
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Track {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
    /// Device pixels per point.
    pub(crate) scale: f64,
}

/// A rectangle in client pixels, with the radius of its ends.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Bar {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) radius: f64,
}

impl Bar {
    fn contains(&self, (x, y): (f64, f64)) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

/// What a press on the bar's zone did.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Press {
    /// Not on the bar's zone: the view's own.
    Missed,
    /// On the bar: a drag starts. The view takes the pointer's capture.
    Grabbed,
    /// On the track before or after the bar: a page that way, to this
    /// offset. The view takes the capture too, so the release is the bar's.
    Paged(f64),
}

/// One axis's bar: its state between pointer messages.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct ScrollIndicator {
    pub(crate) axis: Axis,
    hot: bool,
    /// While dragged: where along the bar it was grabbed, pixels from its
    /// start.
    grab: Option<f64>,
}

impl ScrollIndicator {
    pub(crate) const fn new(axis: Axis) -> Self {
        Self {
            axis,
            hot: false,
            grab: None,
        }
    }

    /// Whether it is wide: near the pointer, or dragged.
    pub(crate) fn wide(&self) -> bool {
        self.hot || self.grab.is_some()
    }

    #[cfg(test)]
    pub(crate) fn dragging(&self) -> bool {
        self.grab.is_some()
    }

    /// The track's length and where it starts along the axis, pixels.
    fn run(&self, track: &Track) -> (f64, f64) {
        let inset = INSET * track.scale;
        match self.axis {
            Axis::Vertical => (track.y + inset, (track.height - 2.0 * inset).max(0.0)),
            Axis::Horizontal => (track.x + inset, (track.width - 2.0 * inset).max(0.0)),
        }
    }

    /// The bar's span along the track, pixels: (start, length).
    fn span(&self, extent: Extent, track: &Track) -> (f64, f64) {
        let (start, run) = self.run(track);
        let min = (MIN_LENGTH * track.scale).min(run);
        let length = (run * extent.visible / extent.total).max(min).min(run);
        let room = run - length;
        let at = extent.offset.clamp(0.0, extent.range());
        let range = extent.range();
        let offset = if range > 0.0 { room * at / range } else { 0.0 };
        (start + offset, length)
    }

    /// The bar to paint, in client pixels; `None` while the content fits.
    /// Whole pixels across the axis, so it is crisp at any scale.
    pub(crate) fn thumb(&self, extent: Extent, track: &Track) -> Option<Bar> {
        if !extent.overflows() {
            return None;
        }
        let (start, length) = self.span(extent, track);
        let thick = ((if self.wide() { WIDE } else { THIN }) * track.scale)
            .round()
            .max(1.0);
        let inset = (INSET * track.scale).round();
        let bar = match self.axis {
            Axis::Vertical => Bar {
                x: track.x + track.width - inset - thick,
                y: start,
                width: thick,
                height: length,
                radius: thick / 2.0,
            },
            Axis::Horizontal => Bar {
                x: start,
                y: track.y + track.height - inset - thick,
                width: length,
                height: thick,
                radius: thick / 2.0,
            },
        };
        Some(bar)
    }

    /// The zone near the edge where the pointer widens the bar and a press
    /// is the bar's.
    fn zone(&self, track: &Track) -> Bar {
        let deep = HOT_ZONE * track.scale;
        match self.axis {
            Axis::Vertical => Bar {
                x: track.x + track.width - deep,
                y: track.y,
                width: deep,
                height: track.height,
                radius: 0.0,
            },
            Axis::Horizontal => Bar {
                x: track.x,
                y: track.y + track.height - deep,
                width: track.width,
                height: deep,
                radius: 0.0,
            },
        }
    }

    /// Whether `at` is where the bar takes the pointer (only while the
    /// content overflows).
    pub(crate) fn takes(&self, extent: Extent, track: &Track, at: (f64, f64)) -> bool {
        extent.overflows() && self.zone(track).contains(at)
    }

    /// The pointer moved to `at` (`None`: it left the view). Returns
    /// whether the bar changed width, so the view repaints it.
    pub(crate) fn pointer_moved(
        &mut self,
        extent: Extent,
        track: &Track,
        at: Option<(f64, f64)>,
    ) -> bool {
        let hot = at.is_some_and(|at| self.takes(extent, track, at));
        let changed = hot != self.hot;
        self.hot = hot;
        changed
    }

    /// A primary press at `at`.
    pub(crate) fn press(&mut self, extent: Extent, track: &Track, at: (f64, f64)) -> Press {
        if !self.takes(extent, track, at) {
            return Press::Missed;
        }
        let (start, length) = self.span(extent, track);
        let along = self.along(at);
        if along >= start && along < start + length {
            self.grab = Some(along - start);
            self.hot = true;
            return Press::Grabbed;
        }
        let page = extent.visible;
        let to = if along < start {
            extent.offset - page
        } else {
            extent.offset + page
        };
        Press::Paged(to.clamp(0.0, extent.range()))
    }

    fn along(&self, (x, y): (f64, f64)) -> f64 {
        match self.axis {
            Axis::Vertical => y,
            Axis::Horizontal => x,
        }
    }

    /// The pointer moved to `at` while the bar is dragged: the offset the
    /// view scrolls to, in proportion; `None` when it is not dragged.
    pub(crate) fn drag(&mut self, extent: Extent, track: &Track, at: (f64, f64)) -> Option<f64> {
        let grab = self.grab?;
        let (start, run) = self.run(track);
        let (_, length) = self.span(extent, track);
        let room = run - length;
        if room <= 0.0 {
            return Some(extent.offset);
        }
        let bar_start = (self.along(at) - grab - start).clamp(0.0, room);
        Some(extent.range() * bar_start / room)
    }

    /// The press ended. Returns whether the bar was dragged.
    pub(crate) fn release(&mut self) -> bool {
        self.grab.take().is_some()
    }
}

/// One `WHEEL_DELTA`: a notch of a mouse wheel.
pub(crate) const WHEEL_DELTA: i32 = 120;

/// What `SPI_GETWHEELSCROLLLINES` answers for "one page per notch".
pub(crate) const WHEEL_PAGE: u32 = u32::MAX;

/// Wheel and touchpad deltas, to the pixel: a touchpad sends small deltas
/// many times a second, and each moves the view by its share of a notch.
/// What does not make a whole pixel waits for the next one, so nothing is
/// lost and nothing moves by half a pixel.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) struct Wheel {
    rest: f64,
}

impl Wheel {
    /// `delta` (positive away from the user, as Windows reports it, which
    /// scrolls up) at `lines` lines a notch (or [`WHEEL_PAGE`]), each line
    /// `line` pixels, the page `page` pixels: the whole pixels to scroll
    /// by, down for positive.
    pub(crate) fn scroll(&mut self, delta: i32, lines: u32, line: f64, page: f64) -> i64 {
        let per_notch = if lines == WHEEL_PAGE {
            page
        } else {
            f64::from(lines) * line
        };
        let by = -f64::from(delta) / f64::from(WHEEL_DELTA) * per_notch + self.rest;
        let whole = by.trunc();
        self.rest = by - whole;
        whole as i64
    }

    #[cfg(test)]
    /// The direction changed, or the view was scrolled another way: the
    /// remainder goes.
    pub(crate) fn reset(&mut self) {
        self.rest = 0.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(scale: f64) -> Track {
        Track {
            x: 0.0,
            y: 32.0 * scale,
            width: 400.0 * scale,
            height: 300.0 * scale,
            scale,
        }
    }

    #[test]
    fn the_bar_is_the_visible_share_of_the_track_at_the_trailing_edge() {
        let ind = ScrollIndicator::new(Axis::Vertical);
        let t = track(1.0);
        assert_eq!(
            ind.thumb(
                Extent {
                    offset: 0.0,
                    visible: 300.0,
                    total: 300.0
                },
                &t
            ),
            None
        );
        let bar = ind
            .thumb(
                Extent {
                    offset: 0.0,
                    visible: 300.0,
                    total: 600.0,
                },
                &t,
            )
            .expect("overflows");
        // The run is 300 less the insets: 296; half of it is the bar.
        assert_eq!((bar.y, bar.height), (34.0, 148.0));
        assert_eq!((bar.x, bar.width, bar.radius), (395.0, 3.0, 1.5));
        let end = ind
            .thumb(
                Extent {
                    offset: 300.0,
                    visible: 300.0,
                    total: 600.0,
                },
                &t,
            )
            .unwrap();
        assert_eq!(end.y + end.height, 32.0 + 300.0 - 2.0);
    }

    #[test]
    fn a_million_rows_keep_a_bar_long_enough_to_grab() {
        let ind = ScrollIndicator::new(Axis::Vertical);
        let t = track(1.5);
        let bar = ind
            .thumb(
                Extent {
                    offset: 12e6,
                    visible: 300.0,
                    total: 24e6,
                },
                &t,
            )
            .unwrap();
        assert_eq!(bar.height, MIN_LENGTH * 1.5);
        // Halfway, to well within a pixel.
        let (start, run) = (t.y + 3.0, t.height - 6.0);
        let middle = start + (run - bar.height) / 2.0;
        assert!((bar.y - middle).abs() < 0.01, "{} vs {middle}", bar.y);
    }

    #[test]
    fn the_pointer_near_the_edge_widens_the_bar_and_leaving_narrows_it() {
        let mut ind = ScrollIndicator::new(Axis::Vertical);
        let t = track(2.0);
        let e = Extent {
            offset: 0.0,
            visible: 300.0,
            total: 900.0,
        };
        assert!(!ind.pointer_moved(e, &t, Some((100.0, 100.0))));
        assert!(ind.pointer_moved(e, &t, Some((795.0, 100.0))));
        assert_eq!(ind.thumb(e, &t).unwrap().width, 12.0);
        assert!(ind.pointer_moved(e, &t, None));
        assert_eq!(ind.thumb(e, &t).unwrap().width, 6.0);
        // Content that fits has no bar to widen.
        let fits = Extent {
            offset: 0.0,
            visible: 300.0,
            total: 300.0,
        };
        assert!(!ind.pointer_moved(fits, &t, Some((795.0, 100.0))));
    }

    #[test]
    fn dragging_the_bar_moves_the_content_in_proportion_and_a_track_press_pages() {
        let mut ind = ScrollIndicator::new(Axis::Vertical);
        let t = track(1.0);
        let e = Extent {
            offset: 0.0,
            visible: 300.0,
            total: 1200.0,
        };
        let bar = ind.thumb(e, &t).unwrap();
        assert_eq!(ind.press(e, &t, (50.0, bar.y + 1.0)), Press::Missed);
        assert_eq!(ind.press(e, &t, (396.0, bar.y + 10.0)), Press::Grabbed);
        // The bar is 74 of a 296 run: 222 to move it through 900 points.
        let to = ind.drag(e, &t, (396.0, bar.y + 10.0 + 111.0)).unwrap();
        assert!((to - 450.0).abs() < 1e-9, "{to}");
        let end = ind.drag(e, &t, (396.0, 10_000.0)).unwrap();
        assert_eq!(end, 900.0);
        assert!(ind.release());
        assert!(!ind.dragging());
        // Below the bar: one page down.
        assert_eq!(ind.press(e, &t, (396.0, 300.0)), Press::Paged(300.0));
        let e = Extent { offset: 600.0, ..e };
        assert_eq!(ind.press(e, &t, (396.0, 40.0)), Press::Paged(300.0));
    }

    #[test]
    fn a_horizontal_bar_runs_along_the_bottom() {
        let ind = ScrollIndicator::new(Axis::Horizontal);
        let t = track(1.0);
        let bar = ind
            .thumb(
                Extent {
                    offset: 0.0,
                    visible: 400.0,
                    total: 800.0,
                },
                &t,
            )
            .unwrap();
        assert_eq!((bar.y, bar.height), (32.0 + 300.0 - 2.0 - 3.0, 3.0));
        assert_eq!((bar.x, bar.width), (2.0, 198.0));
    }

    #[test]
    fn wheel_notches_scroll_lines_and_a_touchpad_scrolls_to_the_pixel() {
        let mut wheel = Wheel::default();
        // A notch away from the user: three 20-pixel lines up.
        assert_eq!(wheel.scroll(120, 3, 20.0, 300.0), -60);
        assert_eq!(wheel.scroll(-120, 3, 20.0, 300.0), 60);
        // "One page per notch".
        assert_eq!(wheel.scroll(-120, WHEEL_PAGE, 20.0, 300.0), 300);
        // A touchpad: 1/120 of a notch is half a pixel here; two make one.
        let mut pad = Wheel::default();
        assert_eq!(pad.scroll(-1, 3, 20.0, 300.0), 0);
        assert_eq!(pad.scroll(-1, 3, 20.0, 300.0), 1);
        // Forty small deltas add up to exactly a notch.
        let mut pad = Wheel::default();
        let total: i64 = (0..40).map(|_| pad.scroll(-3, 3, 20.0, 300.0)).sum();
        assert_eq!(total, 60);
        pad.reset();
        assert_eq!(pad.scroll(-1, 3, 20.0, 300.0), 0);
    }
}
