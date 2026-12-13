//! WS-9 Phase A acceptance checks on the real examples: the root view fills
//! the window (counter, todo) and no control is laid out below its
//! platform minimum size (gallery). The layout goldens record the same
//! frames; these checks state the properties, so a re-bless cannot quietly
//! lose them.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::{DefaultMetrics, NativeParent, PlatformMetrics, Rect, WindowId};
use aluminium_testkit::examples::Example;
use aluminium_testkit::headless::tree_of;

const WINDOW: WindowId = WindowId(1);

/// `example` resized to each of its three snapshot sizes (minimum,
/// default, large), each a fresh app, as the layout goldens do.
fn at_three_sizes(name: &str) -> Vec<(f32, f32, HeadlessUi)> {
    let example = Example::named(name);
    let spec = &example.app().windows[0];
    let sizes = [
        (spec.min_width, spec.min_height),
        (spec.width, spec.height),
        (1280.0, 900.0),
    ];
    sizes
        .into_iter()
        .map(|(w, h)| {
            let mut ui = HeadlessUi::new(example.app());
            ui.resize(WINDOW, w, h);
            (w, h, ui)
        })
        .collect()
}

fn frame(ui: &HeadlessUi, text: &str) -> Rect {
    ui.widget(
        ui.find_by_text(text)
            .unwrap_or_else(|| panic!("no {text:?}")),
    )
    .frame
}

/// The one list's widget (its surface, with the list role).
fn the_list(ui: &HeadlessUi) -> aluminium_core::WidgetId {
    let lists: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.a11y_role == Some(aluminium_core::AccessibilityRole::List))
        .map(|(&id, _)| id)
        .collect();
    let [list] = lists[..] else {
        panic!("one list, got {lists:?}")
    };
    list
}

/// Where `id`'s frame is in window coordinates: its own frame offset by
/// every ancestor's (scroll views are unscrolled here).
fn in_window(ui: &HeadlessUi, id: aluminium_core::WidgetId) -> Rect {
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
fn counter_content_is_vertically_centred_at_all_three_sizes() {
    for (w, h, ui) in at_three_sizes("counter-rs") {
        // The counter centres its column of label, buttons and reset: the
        // block from the label's top to the reset button's bottom.
        let label = frame(&ui, "0");
        let reset = frame(&ui, "Reset");
        let (top, bottom) = (label.y, reset.y + reset.height);
        let off = ((top + bottom) / 2.0 - h / 2.0).abs();
        assert!(
            off <= 0.5,
            "{w}x{h}: content {top}..{bottom} is not centred (off by {off})"
        );
    }
}

#[test]
fn todo_list_has_room_and_the_footer_sits_at_the_bottom() {
    // `HeadlessUi` lays out with `DefaultMetrics`, whatever the host, and
    // the page's margin is the theme's window margin.
    let margin = DefaultMetrics.layout_metrics().window_margin;
    for (w, h, ui) in at_three_sizes("todo-rs") {
        // The list (in window coordinates) takes the height the entry row
        // and the footer leave.
        let list = in_window(&ui, the_list(&ui));
        assert!(list.height > 0.0, "{w}x{h}: {list:?}");
        // The footer row is the last thing in the window: its button's
        // bottom edge is the window's bottom less the page's margin.
        let clear = frame(&ui, "Clear Completed");
        assert_eq!(clear.y + clear.height, h - margin, "{w}x{h}: {clear:?}");
        assert!(list.y + list.height <= clear.y, "{w}x{h}: {list:?}");
        let add = frame(&ui, "Add");
        assert!(list.y >= add.y + add.height, "{w}x{h}: {list:?}");
    }
}

#[test]
fn no_gallery_control_is_below_its_min_size_at_its_minimum_window() {
    // The gallery's minimum window (WS-11 C1); its first page is the
    // state matrix of every control.
    let mut ui = HeadlessUi::new(Example::named("gallery-rs").app());
    ui.resize(WINDOW, 480.0, 400.0);
    let tree = tree_of(&ui);
    let mut checked = 0;
    for node in &tree.nodes {
        let widget = ui.widget(node.id);
        let metrics = DefaultMetrics.control_metrics(widget.kind, widget.control_size);
        // The minimum layout enforces (capped at the default size), so this
        // check and layout agree. The gallery's controls use body text.
        let body = DefaultMetrics.body_font().size;
        let Some(min) = metrics.effective_min_size(body, body) else {
            continue;
        };
        checked += 1;
        let f = widget.frame;
        assert!(
            f.width >= min.width && f.height >= min.height,
            "{:?} {} is {}x{}, below its minimum {}x{}",
            widget.kind,
            node.id,
            f.width,
            f.height,
            min.width,
            min.height
        );
    }
    // Sliders, text fields, a progress bar, a switch and dividers.
    assert!(checked >= 8, "only {checked} controls have a minimum");
}
