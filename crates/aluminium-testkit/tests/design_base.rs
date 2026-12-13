//! WS-9 Phase A acceptance checks on the real examples: the root view fills
//! the window (counter, todo) and no control is laid out below its
//! platform minimum size (gallery). The layout goldens record the same
//! frames; these checks state the properties, so a re-bless cannot quietly
//! lose them.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::{DefaultMetrics, NativeParent, PlatformMetrics, Rect, WidgetKind, WindowId};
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

/// The frame of the one `Scroll` inside the window's root scroll view.
fn list_scroll(ui: &HeadlessUi) -> Rect {
    let root = ui.native_children(NativeParent::Window(WINDOW));
    let [page] = root[..] else {
        panic!("one root view, got {root:?}")
    };
    assert_eq!(ui.widget(page).kind, WidgetKind::Scroll, "the page scrolls");
    let lists: Vec<_> = ui
        .native_children(NativeParent::ScrollContent(page))
        .into_iter()
        .filter(|&id| ui.widget(id).kind == WidgetKind::Scroll)
        .collect();
    let [list] = lists[..] else {
        panic!("one list, got {lists:?}")
    };
    ui.widget(list).frame
}

#[test]
fn counter_content_is_vertically_centred_at_all_three_sizes() {
    for (w, h, ui) in at_three_sizes("counter-rs") {
        // The counter centres its column of label, buttons and reset: the
        // block from the label's top to the reset button's bottom.
        let label = frame(&ui, "Count: 0");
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
fn todo_scroll_has_room_and_the_footer_sits_at_the_bottom() {
    for (w, h, ui) in at_three_sizes("todo-rs") {
        // The list's scroll view, inside the page's own (since WS-9B a
        // page's content is always in a scroll view).
        let scroll = list_scroll(&ui);
        assert!(scroll.height > 0.0, "{w}x{h}: {scroll:?}");
        // The footer row is the last thing in the window: its button's
        // bottom edge is the window's bottom less the 16pt padding.
        let clear = frame(&ui, "Clear completed");
        assert_eq!(clear.y + clear.height, h - 16.0, "{w}x{h}: {clear:?}");
        assert!(scroll.y + scroll.height <= clear.y, "{w}x{h}");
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
