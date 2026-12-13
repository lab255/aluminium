//! At its minimum size the colour mixer fits in its window with the page's
//! margin kept on every side: no widget runs past it, so the groups don't
//! overlap the window's edges. `tests/native_fit.rs` checks the same with
//! GTK's real control metrics.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod colors;

use aluminium::headless::HeadlessUi;
use aluminium::{DefaultMetrics, NativeParent, PlatformMetrics, Rect, WidgetId, WindowId};

/// `id`'s frame in window coordinates (the page's scroll view is
/// unscrolled), and whether it or an ancestor is hidden.
fn in_window(ui: &HeadlessUi, id: WidgetId) -> (Rect, bool) {
    let mut f = ui.widget(id).frame;
    let mut hidden = ui.widget(id).hidden;
    let mut parent = ui.widget(id).parent;
    while let NativeParent::ScrollContent(p) | NativeParent::SurfaceContent(p) = parent {
        let pf = ui.widget(p).frame;
        f.x += pf.x;
        f.y += pf.y;
        hidden |= ui.widget(p).hidden;
        parent = ui.widget(p).parent;
    }
    (f, hidden)
}

#[test]
fn every_widget_keeps_the_page_margin_at_the_minimum_size() {
    let spec = &colors::app().windows[0];
    let (w, h) = (spec.min_width, spec.min_height);
    let mut ui = HeadlessUi::new(colors::app());
    ui.resize(WindowId(1), w, h);
    // `HeadlessUi` lays out with `DefaultMetrics`, whatever the host.
    let margin = DefaultMetrics.layout_metrics().window_margin;
    let mut checked = 0;
    for (&id, widget) in &ui.widgets {
        // The page's own scroll view is the whole window; its content is
        // what keeps the margin.
        if widget.kind == aluminium::WidgetKind::Scroll
            && widget.parent == aluminium::NativeParent::Window(WindowId(1))
        {
            continue;
        }
        // A form keeps the cells of the presenters it is not using, hidden
        // and empty: they are not on screen.
        let (f, hidden) = in_window(&ui, id);
        if hidden || f.width == 0.0 || f.height == 0.0 {
            continue;
        }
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
    // At least the three sliders, the switch, the swatch and its two
    // labels, and the seven segments with their labels.
    assert!(checked >= 21, "only {checked} widgets checked");
}
