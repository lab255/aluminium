//! The glyphs the themed controls draw, as [`ShapePath`]s on a 16 × 16
//! view box. A glyph is scaled to its shape's frame (each axis
//! independently), so give the shape a square frame; strokes keep their
//! width in points.
//!
//! They are public so app code and components draw the same marks
//! (a check mark in a list row, a chevron in a disclosure).
//!
//! The coordinates are the glyphs' design, in the view box: they are
//! geometry, not spacing, so they are literals.

use crate::protocol::{PathCommand, ShapePath, Size};
use crate::view::PathBuilder;

/// The side of every glyph's view box.
pub const VIEW_BOX: f32 = 16.0;

fn glyph() -> PathBuilder {
    PathBuilder::new(VIEW_BOX, VIEW_BOX)
}

/// A check mark, to be stroked (open path).
pub fn check() -> ShapePath {
    glyph()
        .move_to(3.5, 8.5)
        .line_to(6.5, 11.5)
        .line_to(12.5, 4.5)
        .build()
}

/// A horizontal dash (a mixed checkbox), to be stroked.
pub fn dash() -> ShapePath {
    glyph().move_to(4.0, 8.0).line_to(12.0, 8.0).build()
}

/// A downward chevron (a select's face), to be stroked.
pub fn chevron_down() -> ShapePath {
    glyph()
        .move_to(4.0, 6.0)
        .line_to(8.0, 10.0)
        .line_to(12.0, 6.0)
        .build()
}

/// An upward chevron (a stepper's increment), to be stroked.
pub fn chevron_up() -> ShapePath {
    glyph()
        .move_to(4.0, 10.0)
        .line_to(8.0, 6.0)
        .line_to(12.0, 10.0)
        .build()
}

/// A filled dot, centred: a selected radio button's mark.
pub fn dot() -> ShapePath {
    // An ellipse inset to half the box, as cubic arcs.
    let e = PathBuilder::ellipse(VIEW_BOX / 2.0, VIEW_BOX / 2.0);
    let offset = VIEW_BOX / 4.0;
    let commands = e
        .commands
        .into_iter()
        .map(|c| shift(c, offset, offset))
        .collect();
    ShapePath::new(Size::new(VIEW_BOX, VIEW_BOX), commands)
}

/// A magnifying glass (a search field), to be stroked.
pub fn magnifier() -> ShapePath {
    let ring = PathBuilder::ellipse(9.0, 9.0);
    let mut commands: Vec<PathCommand> = ring
        .commands
        .into_iter()
        .map(|c| shift(c, 2.5, 2.5))
        .collect();
    commands.push(PathCommand::MoveTo { x: 10.0, y: 10.0 });
    commands.push(PathCommand::LineTo { x: 13.5, y: 13.5 });
    ShapePath::new(Size::new(VIEW_BOX, VIEW_BOX), commands)
}

/// A cross (clear a field, dismiss), to be stroked.
pub fn cross() -> ShapePath {
    glyph()
        .move_to(5.0, 5.0)
        .line_to(11.0, 11.0)
        .move_to(11.0, 5.0)
        .line_to(5.0, 11.0)
        .build()
}

fn shift(c: PathCommand, dx: f32, dy: f32) -> PathCommand {
    match c {
        PathCommand::MoveTo { x, y } => PathCommand::MoveTo {
            x: x + dx,
            y: y + dy,
        },
        PathCommand::LineTo { x, y } => PathCommand::LineTo {
            x: x + dx,
            y: y + dy,
        },
        PathCommand::QuadTo { cx, cy, x, y } => PathCommand::QuadTo {
            cx: cx + dx,
            cy: cy + dy,
            x: x + dx,
            y: y + dy,
        },
        PathCommand::CubicTo {
            c1x,
            c1y,
            c2x,
            c2y,
            x,
            y,
        } => PathCommand::CubicTo {
            c1x: c1x + dx,
            c1y: c1y + dy,
            c2x: c2x + dx,
            c2y: c2y + dy,
            x: x + dx,
            y: y + dy,
        },
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_glyph_is_a_valid_path_on_the_view_box() {
        for (name, path) in [
            ("check", check()),
            ("dash", dash()),
            ("chevron_down", chevron_down()),
            ("chevron_up", chevron_up()),
            ("dot", dot()),
            ("magnifier", magnifier()),
            ("cross", cross()),
        ] {
            path.validate().unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(path.view_box, Size::new(VIEW_BOX, VIEW_BOX), "{name}");
        }
    }
}
