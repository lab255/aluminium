//! Shapes filled with gradients, and the pixels they must have: one app for
//! the native tests of every backend (WAVE6.md §2.3, §9.9).
//!
//! Each backend's test builds [`app`], captures the window, calls
//! [`check`], clicks "Next", settles, and calls it again. The expected
//! colours are written out, not computed, so they check the interpolation
//! as well as the drawing.

use aluminium_core::inspect::WindowCapture;
use aluminium_core::prelude::*;
use aluminium_core::protocol::{GradientStop, LinearGradient};
use aluminium_core::{PathBuilder, Rgba, Stroke};

pub const WIDTH: f32 = 240.0;
pub const HEIGHT: f32 = 470.0;
/// Every shape is this large, one below the other, `GAP` apart.
const W: f32 = 100.0;
const H: f32 = 30.0;
const PAD: f32 = 20.0;
const GAP: f32 = 5.0;

const RED: Rgba = Rgba::rgb(255, 0, 0);
const GREEN: Rgba = Rgba::rgb(0, 255, 0);
const BLUE: Rgba = Rgba::rgb(0, 0, 255);
const CLEAR_BLACK: Rgba = Rgba::new(0, 0, 0, 0);

fn gradient(from: (f32, f32), to: (f32, f32), stops: &[(f32, Rgba)]) -> LinearGradient {
    let stops = stops.iter().map(|&(at, c)| GradientStop::new(at, c));
    LinearGradient::new(from, to, stops.collect())
}

fn across(stops: &[(f32, Rgba)]) -> LinearGradient {
    gradient((0.0, 0.0), (1.0, 0.0), stops)
}

fn rect() -> Shape {
    // A view box of another shape than the frame: points are fractions of
    // the frame.
    Shape::new(PathBuilder::rect(10.0, 10.0)).width(W).height(H)
}

pub fn app() -> App {
    let window = Window::new("Gradients", || {
        let next = signal(false);
        let column = Column::new()
            .padding(PAD)
            .gap(GAP)
            // 0: along the width.
            .child(rect().gradient(across(&[(0.0, RED), (1.0, BLUE)])))
            // 1: to a transparent colour, not premultiplied.
            .child(rect().gradient(across(&[(0.0, CLEAR_BLACK), (1.0, RED)])))
            // 2: two stops at one place make an edge.
            .child(rect().gradient(across(&[(0.0, RED), (0.5, RED), (0.5, BLUE), (1.0, BLUE)])))
            // 3: the first and last colours run on.
            .child(rect().gradient(gradient(
                (0.25, 0.0),
                (0.75, 0.0),
                &[(0.0, RED), (1.0, BLUE)],
            )))
            // 4: from corner to corner.
            .child(rect().gradient(gradient((0.0, 0.0), (1.0, 1.0), &[(0.0, RED), (1.0, BLUE)])))
            // 5: no line to run along.
            .child(rect().gradient(gradient((0.5, 0.5), (0.5, 0.5), &[(0.0, RED), (1.0, BLUE)])))
            // 6: down, in an ellipse, with an outline over it.
            .child(
                Shape::new(PathBuilder::ellipse(W, H))
                    .gradient(gradient((0.0, 0.0), (0.0, 1.0), &[(0.0, RED), (1.0, BLUE)]))
                    .width(W)
                    .stroke(Stroke::new(GREEN, 12.0)),
            )
            // 7: over another shape, as the saturation and brightness
            // square stacks them.
            .child(
                Column::new()
                    .height(H)
                    .child(rect().fill(GREEN))
                    .child(
                        rect()
                            .gradient(across(&[
                                (0.0, Rgba::rgb(255, 255, 255)),
                                (1.0, Rgba::new(255, 255, 255, 0)),
                            ]))
                            .margin(over()),
                    )
                    .child(
                        rect()
                            .gradient(gradient(
                                (0.0, 0.0),
                                (0.0, 1.0),
                                &[(0.0, CLEAR_BLACK), (1.0, Rgba::rgb(0, 0, 0))],
                            ))
                            .margin(over()),
                    ),
            )
            // 8: another gradient, then none, which shows the fill.
            .child(rect().fill(GREEN).dynamic_gradient(move || {
                (!next.get()).then(|| across(&[(0.0, RED), (1.0, BLUE)]))
            }))
            // 9: other colours.
            .child(rect().dynamic_gradient(move || {
                let end = if next.get() { GREEN } else { BLUE };
                Some(across(&[(0.0, RED), (1.0, end)]))
            }))
            // 10: 60 wide, then 100, by layout alone.
            .child(
                Row::new()
                    .width(W)
                    .child(
                        Shape::new(PathBuilder::rect(10.0, 10.0))
                            .height(H)
                            .grow()
                            .gradient(across(&[(0.0, RED), (1.0, BLUE)])),
                    )
                    .child(
                        Surface::new()
                            .width(40.0)
                            .height(H)
                            .hidden(move || next.get()),
                    ),
            )
            .child(Button::new("Next").on_click(move || next.set(true)));
        Surface::new()
            .background(Rgba::rgb(255, 255, 255))
            .child(column)
            .grow()
            .into()
    });
    App::new().window(
        window
            .size(WIDTH, HEIGHT)
            .appearance(WindowAppearance::Light),
    )
}

/// The margin that puts a shape over the one before it.
fn over() -> Edges {
    Edges {
        top: -H,
        ..Edges::default()
    }
}

/// Each `(shape, x, y, colour)`: where in the shape's frame, as fractions.
type Sample = (usize, f32, f32, [u8; 3]);

const BOTH: &[Sample] = &[
    (0, 0.25, 0.5, [191, 0, 64]),
    (0, 0.5, 0.2, [128, 0, 128]),
    (0, 0.75, 0.9, [64, 0, 191]),
    // Half red at half alpha over white; premultiplied, it would be
    // [255, 128, 128].
    (1, 0.5, 0.5, [191, 128, 128]),
    (1, 0.98, 0.5, [250, 5, 5]),
    (2, 0.45, 0.5, [255, 0, 0]),
    (2, 0.55, 0.5, [0, 0, 255]),
    (3, 0.1, 0.5, [255, 0, 0]),
    (3, 0.5, 0.5, [128, 0, 128]),
    (3, 0.9, 0.5, [0, 0, 255]),
    (4, 0.5, 0.5, [128, 0, 128]),
    // The bands are at right angles to the line in points: the lower left
    // corner is 900 / 10900 along a 100 by 30 frame's diagonal.
    (4, 0.02, 0.98, [230, 0, 25]),
    (4, 0.98, 0.02, [25, 0, 230]),
    (5, 0.1, 0.5, [0, 0, 255]),
    (5, 0.9, 0.5, [0, 0, 255]),
    (6, 0.5, 0.5, [128, 0, 128]),
    (6, 0.5, 0.3, [179, 0, 77]),
    (6, 0.5, 0.05, [0, 255, 0]),
    (6, 0.5, 0.95, [0, 255, 0]),
    (6, 0.02, 0.05, [255, 255, 255]),
    (7, 0.5, 0.02, [125, 250, 125]),
    (7, 0.5, 0.5, [64, 128, 64]),
    (7, 0.98, 0.98, [0, 5, 0]),
];

const BEFORE: &[Sample] = &[
    (8, 0.5, 0.5, [128, 0, 128]),
    (9, 0.5, 0.5, [128, 0, 128]),
    (10, 0.3, 0.5, [128, 0, 128]),
    (10, 0.58, 0.5, [8, 0, 246]),
    (10, 0.7, 0.5, [255, 255, 255]),
];

const AFTER: &[Sample] = &[
    (8, 0.1, 0.5, [0, 255, 0]),
    (8, 0.5, 0.5, [0, 255, 0]),
    (9, 0.5, 0.5, [128, 128, 0]),
    (10, 0.3, 0.5, [179, 0, 77]),
    (10, 0.5, 0.5, [128, 0, 128]),
    (10, 0.9, 0.5, [26, 0, 229]),
];

/// How far a channel may be off: the pixel's middle is not quite the
/// sample's place, and a capture may convert colours once.
const TOLERANCE: u8 = 5;

/// Whether `capture`, of the window's content before or after "Next", has
/// the colours the contract gives.
pub fn check(capture: &WindowCapture, after: bool) -> Result<(), String> {
    let scale = capture.width as f32 / WIDTH;
    let changing = if after { AFTER } else { BEFORE };
    let mut wrong = Vec::new();
    for &(shape, x, y, expected) in BOTH.iter().chain(changing) {
        let px = ((PAD + W * x) * scale) as usize;
        let py = ((PAD + shape as f32 * (H + GAP) + H * y) * scale) as usize;
        let at = (py * capture.width as usize + px) * 4;
        let found = &capture.rgba[at..at + 3];
        if found
            .iter()
            .zip(expected)
            .any(|(f, e)| f.abs_diff(e) > TOLERANCE)
        {
            wrong.push(format!(
                "shape {shape} at ({x}, {y}): {found:?}, not {expected:?}"
            ));
        }
    }
    if wrong.is_empty() {
        Ok(())
    } else {
        Err(wrong.join("\n"))
    }
}
