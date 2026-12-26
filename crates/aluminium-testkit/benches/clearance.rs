//! What the room beside an overlay scroll thumb costs (POL-2): one row of
//! 10,000 changes, with the room and without. Both windows are the same but
//! for `ScrollMetrics::clearance`, and every row has a control the room is
//! for.
//!
//! `cargo bench -p aluminium-testkit --bench clearance` prints both and
//! fails when the room costs more than 10%. The two are timed in turns, a
//! change each, so that a busy machine slows both; the medians are
//! compared. No criterion: it times one after the other.

use aluminium_core::metrics::{ControlMetrics, PlatformMetrics, ScrollMetrics};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Appearance, ControlSize, Mutation, Rgba, SystemColor, TextStyle, WidgetKind,
};
use aluminium_core::theme::Platform;
use aluminium_core::{App, UiCore, Window};
use aluminium_testkit::polish::{Preset, PresetMetrics};
use std::hint::black_box;
use std::time::{Duration, Instant};

const ROWS: usize = 10_000;
const CHANGES: usize = 200;
const MOST: f64 = 1.10;

/// Windows' metrics with a thumb that asks for this much room.
struct Thumb(PresetMetrics, f32);

impl PlatformMetrics for Thumb {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        self.0.control_metrics(kind, size)
    }
    fn body_font(&self) -> TextStyle {
        self.0.body_font()
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        self.0.system_color(color, appearance)
    }
    fn platform(&self) -> Platform {
        self.0.platform()
    }
    fn scroll_metrics(&self) -> ScrollMetrics {
        ScrollMetrics::OVERLAY.with_clearance(self.1)
    }
}

struct Page {
    core: UiCore,
    rows: Signal<Vec<String>>,
}

fn page(clearance: f32) -> Page {
    let rows = signal((0..ROWS).map(|i| format!("Row {i}")).collect::<Vec<_>>());
    let window = Window::new("t", move || {
        Scroll::new(Column::new().child(list_keyed(
            || (0..ROWS).collect::<Vec<_>>(),
            |i| *i,
            move |_, &i| {
                Row::new()
                    .child(Text::dynamic(move || rows.with(|r| r[i].clone())).grow())
                    .child(Button::new("Open").control_style(ControlStyle::Native))
                    .into()
            },
        )))
        .into()
    })
    .size(500.0, 400.0);
    let core = UiCore::new(App::new().window(window));
    core.set_metrics(Thumb(PresetMetrics::new(Preset::Windows), clearance));
    black_box(core.init());
    Page { core, rows }
}

impl Page {
    fn change(&self, n: usize) -> (Duration, Vec<Mutation>) {
        // Rows all over the page, and texts of other lengths.
        let row = n * 7_919 % ROWS;
        let start = Instant::now();
        self.rows
            .update(|rows| rows[row] = format!("Row {row} {}", "x".repeat(1 + n % 7)));
        let batch = self.core.flush();
        (start.elapsed(), batch)
    }
}

fn median(mut times: Vec<Duration>) -> f64 {
    times.sort();
    times[times.len() / 2].as_secs_f64() * 1e3
}

fn main() {
    let (without, with) = (page(0.0), page(9.0));
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for n in 0..CHANGES {
        // The first of the two finds the caches cold: each is, in turn.
        for with_first in [n % 2 == 0, n % 2 != 0] {
            let (page, times) = match with_first {
                true => (&with, &mut b),
                false => (&without, &mut a),
            };
            let (time, batch) = page.change(n);
            assert!(!black_box(batch).is_empty());
            times.push(time);
        }
    }
    let (a, b) = (median(a), median(b));
    let ratio = b / a;
    println!(
        "one row of {ROWS}: {a:.2} ms without the room, {b:.2} ms with it ({:+.1}%)",
        (ratio - 1.0) * 100.0
    );
    assert!(ratio <= MOST, "the room costs more than 10%");
}
