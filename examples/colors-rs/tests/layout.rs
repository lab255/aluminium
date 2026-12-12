//! At its minimum size the colour mixer fits in its window with the page's
//! margin kept on every side: no widget runs past it, so the groups don't
//! overlap the window's edges. `tests/native_fit.rs` checks the same with
//! GTK's real control metrics.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod colors;

use aluminium::headless::HeadlessUi;
use aluminium::{DefaultMetrics, PlatformMetrics, WindowId};

#[test]
fn every_widget_keeps_the_page_margin_at_the_minimum_size() {
    let spec = &colors::app().windows[0];
    let (w, h) = (spec.min_width, spec.min_height);
    let mut ui = HeadlessUi::new(colors::app());
    ui.resize(WindowId(1), w, h);
    // `HeadlessUi` lays out with `DefaultMetrics`, whatever the host.
    let margin = DefaultMetrics.layout_metrics().window_margin;
    let mut checked = 0;
    for widget in ui.widgets.values() {
        // The page's own scroll view is the whole window; its content is
        // what keeps the margin.
        if widget.kind == aluminium::WidgetKind::Scroll
            && widget.parent == aluminium::NativeParent::Window(WindowId(1))
        {
            continue;
        }
        let f = widget.frame;
        assert!(
            f.x >= margin
                && f.y >= margin
                && f.x + f.width <= w - margin
                && f.y + f.height <= h - margin,
            "{:?} {:?} {f:?} is outside the {margin}pt margin of the {w}x{h} window",
            widget.kind,
            widget.text
        );
        checked += 1;
    }
    // Three channel rows of three, the swatch and its two labels, six
    // presets, the checkbox and its hint.
    assert_eq!(checked, 20);
}
