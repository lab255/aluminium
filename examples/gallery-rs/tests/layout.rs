//! The gallery's header fits its narrowest window: the live size readout
//! used to sit beside the heading and run past the window's edge at 320pt.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod gallery;

use aluminium::headless::HeadlessUi;
use aluminium::prelude::*;
use aluminium::{DefaultMetrics, NativeParent, PlatformMetrics, WindowId};

#[test]
fn the_header_fits_the_minimum_window_width() {
    // The same window the example opens, at its minimum size.
    let (w, h) = (320.0, 400.0);
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Aluminium Gallery", gallery::ui)
                .size(760.0, 560.0)
                .min_size(w, h),
        ),
    );
    ui.resize(WindowId(1), w, h);
    let readout = ui
        .find_by_text("320 × 400 pt · Compact")
        .expect("the size readout");
    // `HeadlessUi` lays out with `DefaultMetrics`, whatever the host.
    let margin = DefaultMetrics.layout_metrics().window_margin;
    // Everything placed directly in the page's scroll content (the header,
    // the hint and the sections' scroll view; not the scrolled sections)
    // stays inside the page's margins. A label is measured by its visible
    // text, which is inside its frame by its alignment insets.
    let root = ui.native_children(NativeParent::Window(WindowId(1)));
    let [page] = root[..] else {
        panic!("one root view, got {root:?}")
    };
    let mut checked = 0;
    for (id, widget) in &ui.widgets {
        if widget.parent != NativeParent::ScrollContent(page) {
            continue;
        }
        let insets = DefaultMetrics
            .control_metrics(widget.kind, widget.control_size)
            .alignment_insets;
        let mut f = widget.frame;
        f.x += insets.left;
        f.width -= insets.left + insets.right;
        assert!(
            f.x >= margin && f.x + f.width <= w - margin,
            "{:?} {:?} {f:?} runs past the page's margins at {w}pt",
            widget.kind,
            widget.text
        );
        checked += usize::from(*id == readout);
    }
    assert_eq!(checked, 1, "the readout is placed in the window");
}
