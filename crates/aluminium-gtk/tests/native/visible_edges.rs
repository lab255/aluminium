//! A control's visible edge, not its frame, lines up
//! with the text above it, and the reported insets are where GTK paints.
//! Run at scale 1 by `native.rs` and at scale 2 by `native_hidpi.rs`, left to
//! right and right to left.

use crate::harness::Case;
use aluminium_core::inspect::BackendTestDriver;
use aluminium_core::prelude::*;
use aluminium_core::{Appearance, ControlSize, Rect, WidgetId, WidgetKind, WindowId};
use aluminium_gtk::{Capture, GtkTestDriver};
use std::time::Duration;

const MAIN: WindowId = WindowId(1);
const SETTLE: Duration = Duration::from_millis(300);
const PADDING: f32 = 24.0;

pub const CASES: &[Case] = &[(
    "every_controls_visible_edge_lines_up_with_the_text_above_it",
    every_controls_visible_edge_lines_up_with_the_text_above_it,
)];

/// A column of one of each control, as a form lays them out, with the
/// slider at `value` (0 to 1). Two windows' worth, so each fits the screen
/// at scale 2.
fn app(size: ControlSize, value: f64, half: usize) -> App {
    App::new().window(
        Window::new("Edges", move || {
            let column = VStack::new()
                .padding(PADDING)
                .gap(16.0)
                .align(Align::Start)
                .control_size(size);
            if half == 0 {
                return column
                    .child(Text::new("Heading"))
                    .child(Button::new("Button"))
                    .child(Checkbox::new("Checkbox"))
                    .child(RadioGroup::new(vec!["One".to_string(), "Two".to_string()]))
                    .child(Switch::new())
                    .child(Slider::new(0.0, 1.0).bind(signal(value)))
                    .into();
            }
            column
                .child(TextInput::new())
                .child(SecureInput::new())
                .child(NumberInput::new(0.0, 100.0))
                .child(Select::new(vec!["Choice".to_string()]))
                .child(ProgressBar::new().value(|| 1.0))
                .child(TextArea::new())
                .into()
        })
        .size(360.0, 400.0),
    )
}

/// The first and last painted device columns in the rows of `frame`.
fn ink(capture: &Capture, frame: Rect, scale: f32) -> Option<(f32, f32)> {
    let rows = (frame.y * scale) as usize..((frame.y + frame.height) * scale) as usize;
    let painted = |x: usize| {
        rows.clone()
            .any(|y| capture.pixel(x, y).is_some_and(|p| p.a > 12))
    };
    let first = (0..capture.width).find(|&x| painted(x))?;
    let last = (0..capture.width).rev().find(|&x| painted(x))?;
    Some((first as f32 / scale, (last + 1) as f32 / scale))
}

fn every_controls_visible_edge_lines_up_with_the_text_above_it() {
    let mut problems = Vec::new();
    // Right to left too: GTK mirrors each control inside its frame (the
    // core lays the column out the same way).
    for direction in [gtk4::TextDirection::Ltr, gtk4::TextDirection::Rtl] {
        gtk4::Widget::set_default_direction(direction);
        for size in [ControlSize::Small, ControlSize::Regular, ControlSize::Large] {
            // The knob at one end of its travel, then at the other.
            for (appearance, value) in [(Appearance::Light, 0.0), (Appearance::Dark, 1.0)] {
                for half in [0, 1] {
                    let app = app(size, value, half);
                    let mut driver = GtkTestDriver::new(app).expect("GTK driver");
                    driver.simulate_system_appearance(Some(appearance));
                    driver.pump(SETTLE);
                    let what = format!("{direction:?} {size:?} {appearance:?}");
                    let rtl = direction == gtk4::TextDirection::Rtl;
                    check(&driver, &what, rtl, &mut problems);
                }
            }
        }
    }
    gtk4::Widget::set_default_direction(gtk4::TextDirection::Ltr);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

fn check(driver: &GtkTestDriver, what: &str, rtl: bool, problems: &mut Vec<String>) {
    let scale = driver.scale(MAIN).expect("a scale");
    let capture = driver.capture(MAIN).expect("a capture");
    let widgets: Vec<(WidgetId, WidgetKind)> = driver.widgets();
    assert_eq!(widgets.len(), 6, "{what}: {widgets:?}");
    for (id, kind) in widgets {
        let snapshot = driver.snapshot(id).expect("a snapshot");
        let visible = snapshot.alignment_rect.expect("an alignment rect");
        let Some((left, right)) = ink(&capture, snapshot.frame, scale) else {
            problems.push(format!("{what}: {kind:?} painted nothing"));
            continue;
        };
        let end = visible.x + visible.width;
        if (visible.x - PADDING).abs() > 0.01 {
            problems.push(format!(
                "{what}: {kind:?}'s visible edge is at {}, the column's at {PADDING}",
                visible.x
            ));
        }
        // A slider reaches each edge with its knob at that end (the far
        // end right to left).
        let knob = |end: f64| {
            let end = if rtl { 1.0 - end } else { end };
            kind != WidgetKind::Slider || snapshot.value == Some(end)
        };
        // Glyphs have side bearings, and edges are anti-aliased.
        if knob(0.0) && (left - PADDING).abs() > 1.5 {
            problems.push(format!(
                "{what}: {kind:?} is painted from {left}, the column starts at {PADDING}"
            ));
        }
        // The right edge of a control that ends in text is its line's.
        let ends_in_text = matches!(
            kind,
            WidgetKind::Label | WidgetKind::Checkbox | WidgetKind::RadioGroup
        );
        let slack = if ends_in_text { 4.0 } else { 1.0 };
        if knob(1.0) && (right - end).abs() > slack {
            problems.push(format!(
                "{what}: {kind:?} is painted to {right}, its visible edge is {end}"
            ));
        }
        // What the core was told is what is on screen.
        let size = driver.control_size(id).unwrap_or(ControlSize::Regular);
        let told = driver
            .control_metrics()
            .into_iter()
            .find(|(k, s, _)| *k == kind && *s == size)
            .map(|(_, _, m)| m.alignment_insets.left)
            .expect("metrics");
        let seen = visible.x - snapshot.frame.x;
        if (seen - told).abs() > 0.01 {
            problems.push(format!(
                "{what}: {kind:?}'s inset is {seen}, the core was told {told}"
            ));
        }
    }
}
