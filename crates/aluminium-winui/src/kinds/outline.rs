//! What a surface and a shape work out themselves: outlines, paths, colours
//! and clicks. Plain Rust, tested on every system.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::fmt::Write;

use aluminium_core::protocol::{
    CornerRadii, FillRule, LinearGradient, PathCommand, PointerButton, Rgba, ShapePath,
};

/// Top left, top right, bottom right, bottom left.
type Four = [f32; 4];

fn four(r: CornerRadii) -> Four {
    [r.top_left, r.top_right, r.bottom_right, r.bottom_left]
}

/// The radii to give a XAML `Border` with a border of `width`, so that its
/// outside has the radii `r`: XAML draws them along the middle of the border.
pub fn drawn_radii(r: CornerRadii, width: f32) -> Four {
    four(r).map(|r| (r - width / 2.0).max(0.0))
}

/// The radii inside a border of `width`, where the children are cut.
pub fn inner_radii(r: CornerRadii, width: f32) -> Four {
    four(r).map(|r| (r - width).max(0.0))
}

/// Whether `(x, y)` is on a surface of this size, inside its border of `width`:
/// where the children show.
pub fn is_within((x, y): (f32, f32), (w, h): (f32, f32), radii: CornerRadii, width: f32) -> bool {
    let at = (x - width, y - width);
    let size = (w - 2.0 * width, h - 2.0 * width);
    is_in_corners(at, size, inner_radii(radii, width))
}

/// Whether `(x, y)` is on a surface of this size with rounded corners.
pub fn is_inside(at: (f32, f32), size: (f32, f32), radii: CornerRadii) -> bool {
    is_in_corners(at, size, four(radii))
}

fn is_in_corners((x, y): (f32, f32), (w, h): (f32, f32), radii: Four) -> bool {
    if !(x >= 0.0 && y >= 0.0 && x < w && y < h) {
        return false;
    }
    let [top_left, top_right, bottom_right, bottom_left] = radii;
    // How far in from a corner's two sides.
    let cut =
        |r: f32, dx: f32, dy: f32| dx < r && dy < r && (r - dx).powi(2) + (r - dy).powi(2) > r * r;
    !(cut(top_left, x, y)
        || cut(top_right, w - x, y)
        || cut(bottom_right, w - x, h - y)
        || cut(bottom_left, x, h - y))
}

/// `path` in XAML's own words for a path, in the coordinates of its view box.
pub fn path_data(path: &ShapePath) -> String {
    let mut data = String::from(match path.fill_rule {
        FillRule::EvenOdd => "F0",
        _ => "F1",
    });
    for command in &path.commands {
        // Writing to a string does not fail.
        let _ = match *command {
            PathCommand::MoveTo { x, y } => write!(data, " M{x},{y}"),
            PathCommand::LineTo { x, y } => write!(data, " L{x},{y}"),
            PathCommand::QuadTo { cx, cy, x, y } => write!(data, " Q{cx},{cy} {x},{y}"),
            PathCommand::CubicTo {
                c1x,
                c1y,
                c2x,
                c2y,
                x,
                y,
            } => write!(data, " C{c1x},{c1y} {c2x},{c2y} {x},{y}"),
            PathCommand::Close => write!(data, " Z"),
            _ => Ok(()),
        };
    }
    data
}

/// Steps between two stops of different cover.
const STEPS: u8 = 16;

/// The stops to give XAML. It mixes colours that already have their cover in
/// them, the contract ones that have not: where the cover changes, stops in
/// between make up for it.
pub fn stops(gradient: &LinearGradient) -> Vec<(f32, Rgba)> {
    let mut stops = Vec::new();
    for (i, stop) in gradient.stops.iter().enumerate() {
        let before = i.checked_sub(1).map(|i| gradient.stops[i]);
        if let Some(before) = before.filter(|b| b.color.a != stop.color.a) {
            for step in 1..STEPS {
                let part = f32::from(step) / f32::from(STEPS);
                let at = before.offset + (stop.offset - before.offset) * part;
                stops.push((at, mix(before.color, stop.color, part)));
            }
        }
        stops.push((stop.offset, stop.color));
    }
    stops
}

fn mix(a: Rgba, b: Rgba, part: f32) -> Rgba {
    let mix = |a: u8, b: u8| {
        let (a, b) = (f32::from(a), f32::from(b));
        (a + (b - a) * part).round() as u8
    };
    Rgba::new(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b), mix(a.a, b.a))
}

/// How many presses in a row, by the system's time and distance.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clicks {
    last: Option<Press>,
    count: u32,
}

#[derive(Clone, Copy, Debug)]
struct Press {
    /// In microseconds.
    time: u64,
    at: (f32, f32),
    button: PointerButton,
}

/// The system's double click: its time in microseconds, and the size of the
/// rectangle both presses are in.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub time: u64,
    pub size: (f32, f32),
}

impl Clicks {
    /// One more press: how many that makes.
    pub fn press(
        &mut self,
        time: u64,
        at: (f32, f32),
        button: PointerButton,
        limits: Limits,
    ) -> u32 {
        let again = self.last.is_some_and(|last| {
            last.button == button
                && time.saturating_sub(last.time) <= limits.time
                && (at.0 - last.at.0).abs() <= limits.size.0 / 2.0
                && (at.1 - last.at.1).abs() <= limits.size.1 / 2.0
        });
        self.count = if again { self.count + 1 } else { 1 };
        self.last = Some(Press { time, at, button });
        self.count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aluminium_core::protocol::{GradientStop, Size};

    fn radii(r: [f32; 4]) -> CornerRadii {
        CornerRadii {
            top_left: r[0],
            top_right: r[1],
            bottom_right: r[2],
            bottom_left: r[3],
        }
    }

    #[test]
    fn a_border_takes_half_of_itself_from_the_radii() {
        let r = radii([30.0, 10.0, 2.0, 0.0]);
        assert_eq!(drawn_radii(r, 12.0), [24.0, 4.0, 0.0, 0.0]);
        assert_eq!(inner_radii(r, 12.0), [18.0, 0.0, 0.0, 0.0]);
        assert_eq!(drawn_radii(r, 0.0), [30.0, 10.0, 2.0, 0.0]);
    }

    #[test]
    fn a_cut_corner_is_outside() {
        let r = radii([30.0, 10.0, 40.0, 0.0]);
        let on = |x: f32, y: f32| is_inside((x, y), (160.0, 100.0), r);
        // On the diagonal the arc is at r * (1 - 1 / sqrt 2).
        for (x, y, want) in [
            (8.0, 8.0, false),
            (9.0, 9.0, true),
            (158.0, 2.0, false),
            (156.0, 4.0, true),
            (149.0, 89.0, false),
            (148.0, 88.0, true),
            (0.0, 99.9, true),
            (80.0, 0.0, true),
            (80.0, 100.0, false),
            (-0.1, 50.0, false),
            (160.0, 50.0, false),
        ] {
            assert_eq!(on(x, y), want, "{x}, {y}");
        }
    }

    #[test]
    fn the_border_is_no_place_for_a_child() {
        let r = radii([30.0, 0.0, 0.0, 0.0]);
        let on = |x: f32, y: f32| is_within((x, y), (160.0, 100.0), r, 10.0);
        for (x, y, want) in [
            (2.0, 50.0, false),
            (10.0, 50.0, true),
            (149.0, 89.0, true),
            (150.0, 50.0, false),
            // The inner arc has a radius of 20.
            (15.0, 15.0, false),
            (16.0, 16.0, true),
        ] {
            assert_eq!(on(x, y), want, "{x}, {y}");
        }
    }

    #[test]
    fn a_path_in_xaml_words() {
        use PathCommand::*;
        let path = ShapePath::new(
            Size {
                width: 10.0,
                height: 10.0,
            },
            vec![
                MoveTo { x: 0.0, y: -1.5 },
                LineTo { x: 1e-7, y: 2.0 },
                QuadTo {
                    cx: 1.0,
                    cy: 2.0,
                    x: 3.0,
                    y: 4.0,
                },
                CubicTo {
                    c1x: 1.0,
                    c1y: 2.0,
                    c2x: 3.0,
                    c2y: 4.0,
                    x: 5.0,
                    y: 6.0,
                },
                Close,
            ],
        );
        // No exponent: XAML would take the `e` for a letter of its own.
        assert_eq!(
            path_data(&path),
            "F1 M0,-1.5 L0.0000001,2 Q1,2 3,4 C1,2 3,4 5,6 Z"
        );
        assert!(path_data(&path.fill_rule(FillRule::EvenOdd)).starts_with("F0 "));
    }

    #[test]
    fn only_a_changing_cover_gets_stops_in_between() {
        let stop = GradientStop::new;
        let (red, blue) = (Rgba::rgb(200, 0, 0), Rgba::rgb(0, 0, 200));
        let whole = LinearGradient::new(
            (0.0, 0.0),
            (1.0, 0.0),
            vec![stop(0.0, red), stop(1.0, blue)],
        );
        assert_eq!(stops(&whole), [(0.0, red), (1.0, blue)]);
        let clear = Rgba::new(0, 0, 200, 0);
        let fades = LinearGradient::new(
            (0.0, 0.0),
            (1.0, 0.0),
            vec![stop(0.0, red), stop(0.5, red), stop(1.0, clear)],
        );
        let all = stops(&fades);
        assert_eq!(all.len(), 3 + usize::from(STEPS) - 1);
        assert_eq!(all[2 + 7], (0.75, Rgba::new(100, 0, 100, 128)));
        for (at, color) in all {
            assert_eq!(Some(color), fades.color_at(at), "{at}");
        }
    }

    #[test]
    fn presses_count_within_the_limits() {
        let limits = Limits {
            time: 500_000,
            size: (4.0, 4.0),
        };
        let mut clicks = Clicks::default();
        let mut press = |ms: u64, x: f32, button| clicks.press(ms * 1000, (x, 9.0), button, limits);
        let (left, right) = (PointerButton::Primary, PointerButton::Secondary);
        assert_eq!(press(1000, 10.0, left), 1);
        assert_eq!(press(1300, 11.0, left), 2);
        assert_eq!(press(1700, 11.0, left), 3);
        // Too late, too far, another button.
        assert_eq!(press(2300, 11.0, left), 1);
        assert_eq!(press(2400, 20.0, left), 1);
        assert_eq!(press(2500, 20.0, right), 1);
    }
}
