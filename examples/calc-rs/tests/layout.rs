//! The keypad fills the window at every size (`DESIGN_SYSTEM.md` §8.1):
//! its themed keys stretch, so the five rows share the height under the
//! display and the four keys of a row share its width equally, whatever
//! their labels. The gaps between keys and rows are the theme's control
//! spacing, the display sits that same distance above the first row, and
//! the last row sits on the page's bottom margin.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod calc;

use aluminium::headless::HeadlessUi;
use aluminium::{DefaultMetrics, NativeParent, PlatformMetrics, Rect, WidgetId, WindowId};

const WINDOW: WindowId = WindowId(1);

/// The widget whose test id is `id`.
fn by_test_id(ui: &HeadlessUi, id: &str) -> WidgetId {
    ui.widgets
        .iter()
        .find(|(_, w)| w.a11y_identifier.as_deref() == Some(id))
        .map(|(&wid, _)| wid)
        .unwrap_or_else(|| panic!("no widget with test id {id:?}"))
}

/// `id`'s frame in window coordinates (the page's scroll view is
/// unscrolled).
fn in_window(ui: &HeadlessUi, id: WidgetId) -> Rect {
    let mut f = ui.widget(id).frame;
    let mut parent = ui.widget(id).parent;
    while let NativeParent::ScrollContent(p) | NativeParent::SurfaceContent(p) = parent {
        let pf = ui.widget(p).frame;
        f.x += pf.x;
        f.y += pf.y;
        parent = ui.widget(p).parent;
    }
    f
}

#[test]
fn the_keypad_fills_the_window_at_every_size() {
    let spec = &calc::app().windows[0];
    let sizes = [
        (spec.min_width, spec.min_height),
        (spec.width, spec.height),
        (1280.0, 900.0),
    ];
    // `HeadlessUi` lays out with `DefaultMetrics`, whatever the host.
    let layout = DefaultMetrics.layout_metrics();
    let rows = [
        ["C", "±", "%", "÷"],
        ["7", "8", "9", "×"],
        ["4", "5", "6", "−"],
        ["1", "2", "3", "+"],
        ["0", ".", "⌫", "="],
    ];
    let mut heights = Vec::new();
    for (w, h) in sizes {
        let mut ui = HeadlessUi::new(calc::app());
        ui.resize(WINDOW, w, h);
        let key = |k: &str| in_window(&ui, by_test_id(&ui, &format!("key-{k}")));
        let frames: Vec<Vec<Rect>> = rows
            .iter()
            .map(|row| row.iter().map(|k| key(k)).collect())
            .collect();
        for row in &frames {
            for pair in row.windows(2) {
                let gap = pair[1].x - (pair[0].x + pair[0].width);
                assert_eq!(gap, layout.control, "{w}x{h}: keys {pair:?}");
                assert!(
                    (pair[1].width - pair[0].width).abs() <= 1.0,
                    "{w}x{h}: keys of unequal width {pair:?}"
                );
            }
            // The row spans the page between its margins.
            assert_eq!(row[0].x, layout.window_margin, "{w}x{h}");
            let last = row[3];
            assert!(
                (last.x + last.width - (w - layout.window_margin)).abs() <= 0.5,
                "{w}x{h}: row ends at {}",
                last.x + last.width
            );
        }
        for pair in frames.windows(2) {
            let gap = pair[1][0].y - (pair[0][0].y + pair[0][0].height);
            assert_eq!(gap, layout.control, "{w}x{h}: rows {pair:?}");
        }
        let display = in_window(&ui, by_test_id(&ui, "display"));
        assert_eq!(
            frames[0][0].y - (display.y + display.height),
            layout.control,
            "{w}x{h}: display {display:?} is not just above the keys"
        );
        // The keypad reaches the page's bottom margin.
        let bottom = frames[4][0];
        assert_eq!(
            bottom.y + bottom.height,
            h - layout.window_margin,
            "{w}x{h}"
        );
        heights.push(frames[0][0].height);
    }
    assert!(
        heights.windows(2).all(|p| p[1] > p[0]),
        "the keys do not grow with the window: heights {heights:?} at {sizes:?}"
    );
}
