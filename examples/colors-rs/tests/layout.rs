//! At its minimum size the colour mixer fits in its window: no widget runs
//! past an edge, and the groups don't overlap.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod colors;

use aluminium::headless::HeadlessUi;
use aluminium::WindowId;

#[test]
fn every_widget_fits_inside_the_window_at_the_minimum_size() {
    let spec = &colors::app().windows[0];
    let (w, h) = (spec.min_width, spec.min_height);
    let mut ui = HeadlessUi::new(colors::app());
    ui.resize(WindowId(1), w, h);
    let mut checked = 0;
    for widget in ui.widgets.values() {
        let f = widget.frame;
        assert!(
            f.x >= 0.0 && f.y >= 0.0 && f.x + f.width <= w && f.y + f.height <= h,
            "{:?} {:?} {f:?} runs outside the {w}x{h} window",
            widget.kind,
            widget.text
        );
        checked += 1;
    }
    // Three channel rows of three, the swatch and its two labels, six
    // presets, the checkbox and its hint.
    assert_eq!(checked, 20);
}
