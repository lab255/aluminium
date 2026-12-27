//! What the room beside an overlay scroll thumb costs (POL-2): one row of
//! 10,000 changes, with the room and without. Both windows are the same but
//! for `ScrollMetrics::clearance`, and every row has a control the room is
//! for.
//!
//! `cargo bench -p aluminium-testkit --bench clearance` prints both and
//! fails when the room costs more than 10%. The two take turns, a change
//! each, and it is the thread's own processor time that counts, so that a
//! busy machine has little say; what is compared is the median of the
//! turns' ratios. No criterion: it times one benchmark after the other.

use aluminium_core::metrics::{ControlMetrics, PlatformMetrics, ScrollMetrics};
use aluminium_core::prelude::*;
use aluminium_core::protocol::{
    Appearance, ControlSize, Mutation, Rgba, SystemColor, TextStyle, WidgetKind,
};
use aluminium_core::theme::Platform;
use aluminium_core::{App, UiCore, Window};
use aluminium_testkit::polish::{Preset, PresetMetrics};
use std::hint::black_box;
use std::time::Duration;

const ROWS: usize = 10_000;
const CHANGES: usize = 200;
const MOST: f64 = 1.10;

/// The processor time of this thread so far.
#[cfg(unix)]
fn now() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is valid for writes.
    let failed = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    assert_eq!(failed, 0);
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

/// Where the thread's own time is not to be had: the clock's.
#[cfg(not(unix))]
fn now() -> Duration {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed()
}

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
        let start = now();
        self.rows
            .update(|rows| rows[row] = format!("Row {row} {}", "x".repeat(1 + n % 7)));
        let batch = self.core.flush();
        (now() - start, batch)
    }
}

fn median(mut of: Vec<f64>) -> f64 {
    of.sort_by(f64::total_cmp);
    of[of.len() / 2]
}

fn main() {
    let (without, with) = (page(0.0), page(9.0));
    let (mut a, mut b) = (Vec::new(), Vec::new());
    for n in 0..CHANGES {
        // Each goes first in turn: the first finds the caches cold.
        for with_room in [n % 2 == 0, n % 2 != 0] {
            let (page, times) = match with_room {
                true => (&with, &mut b),
                false => (&without, &mut a),
            };
            let (time, batch) = page.change(n);
            assert!(!black_box(batch).is_empty());
            times.push(time.as_secs_f64() * 1e3);
        }
    }
    let ratio = median(a.iter().zip(&b).map(|(a, b)| b / a).collect());
    println!(
        "one row of {ROWS}: {:.2} ms without the room, {:.2} ms with it ({:+.1}%)",
        median(a),
        median(b),
        (ratio - 1.0) * 100.0
    );
    assert!(ratio <= MOST, "the room costs more than 10%");
}
