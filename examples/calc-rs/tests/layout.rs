//! The keypad stays one compact group at every window size (design review
//! finding B11): its keys keep their natural height (a native bezel does
//! not stretch, so a stretched frame leaves it floating in a tall cell), the
//! gaps between rows are the theme's control spacing however tall the
//! window is, and the display sits that same distance above the first row.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod calc;

use aluminium::headless::HeadlessUi;
use aluminium::{DefaultMetrics, PlatformMetrics, Rect, WidgetKind, WindowId};

const WINDOW: WindowId = WindowId(1);

fn frame(ui: &HeadlessUi, text: &str) -> Rect {
    ui.widget(
        ui.find_by_text(text)
            .unwrap_or_else(|| panic!("no {text:?}")),
    )
    .frame
}

#[test]
fn the_keypad_stays_one_group_at_every_window_size() {
    let spec = &calc::app().windows[0];
    let sizes = [
        (spec.min_width, spec.min_height),
        (spec.width, spec.height),
        (1280.0, 900.0),
    ];
    // `HeadlessUi` lays out with `DefaultMetrics`, whatever the host.
    let layout = DefaultMetrics.layout_metrics();
    let mut key_heights = Vec::new();
    for (w, h) in sizes {
        let mut ui = HeadlessUi::new(calc::app());
        ui.resize(WINDOW, w, h);
        // The first key of each row, top to bottom.
        let rows: Vec<Rect> = ["C", "7", "4", "1", "."]
            .iter()
            .map(|key| frame(&ui, key))
            .collect();
        key_heights.push(rows[0].height);
        for pair in rows.windows(2) {
            let gap = pair[1].y - (pair[0].y + pair[0].height);
            assert_eq!(gap, layout.control, "{w}x{h}: rows {pair:?}");
        }
        // The display is the window's only label (the keys are buttons).
        let display = ui.widget(ui.only(WidgetKind::Label)).frame;
        assert_eq!(
            rows[0].y - (display.y + display.height),
            layout.control,
            "{w}x{h}: display {display:?} is not just above the keys"
        );
        // The group sits on the page's bottom margin.
        let last = rows[4];
        assert_eq!(last.y + last.height, h - layout.window_margin, "{w}x{h}");
    }
    assert!(
        key_heights.iter().all(|&k| k == key_heights[0]),
        "the keys stretch with the window: heights {key_heights:?} at {sizes:?}"
    );
}
