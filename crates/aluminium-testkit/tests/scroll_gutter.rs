//! WS-9 Phase D acceptance "gutter": with a platform whose scroll bars
//! take room from the viewport, the gallery's overflowing scroll views lay
//! their content out in the narrower viewport; with overlay scroll bars
//! (or a zero gutter) nothing moves.
//!
//! Backlog: "gallery right column clipped at 760pt" (WAVE4B §1.4 W5).

use aluminium_core::headless::HeadlessUi;
use aluminium_core::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics, ScrollMetrics};
use aluminium_core::protocol::{
    Appearance, ControlSize, NativeParent, Rect, Rgba, SystemColor, TextStyle, WidgetKind,
};
use aluminium_core::theme::{LayoutMetrics, Platform};
use aluminium_core::WidgetId;
use aluminium_testkit::examples::ALL;
use std::collections::BTreeMap;

/// [`DefaultMetrics`] with other scroll bars.
struct Scrollbars(ScrollMetrics);

impl PlatformMetrics for Scrollbars {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> TextStyle {
        DefaultMetrics.body_font()
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> Platform {
        DefaultMetrics.platform()
    }
    fn layout_metrics(&self) -> LayoutMetrics {
        DefaultMetrics.layout_metrics()
    }
    fn scroll_metrics(&self) -> ScrollMetrics {
        self.0
    }
}

const GUTTER: f32 = 17.0;
const SIZE: (f32, f32) = (760.0, 560.0);

fn gallery(metrics: Option<ScrollMetrics>) -> HeadlessUi {
    let gallery = ALL
        .iter()
        .find(|e| e.name == "gallery-rs")
        .expect("the gallery");
    let mut ui = match metrics {
        Some(m) => HeadlessUi::with_metrics(gallery.app(), Scrollbars(m)),
        None => HeadlessUi::new(gallery.app()),
    };
    let window = ui.window_of(*ui.widgets.keys().next().expect("a widget"));
    ui.resize(window, SIZE.0, SIZE.1);
    ui
}

/// Every widget's frame, by id.
fn frames(ui: &HeadlessUi) -> BTreeMap<WidgetId, Rect> {
    ui.widgets.iter().map(|(id, w)| (*id, w.frame)).collect()
}

/// `id`'s frame in the coordinates of `scroll`'s content, if `id` is inside
/// it.
fn in_scroll(ui: &HeadlessUi, id: WidgetId, scroll: WidgetId) -> Option<Rect> {
    let mut frame = ui.widget(id).frame;
    let mut parent = ui.widget(id).parent;
    loop {
        match parent {
            NativeParent::ScrollContent(p) if p == scroll => return Some(frame),
            NativeParent::Window(_) => return None,
            NativeParent::ScrollContent(p) | NativeParent::SurfaceContent(p) => {
                let up = ui.widget(p);
                frame.x += up.frame.x;
                frame.y += up.frame.y;
                parent = up.parent;
            }
            _ => return None,
        }
    }
}

#[test]
fn a_non_overlay_gutter_keeps_the_gallerys_content_out_from_under_the_scroll_bar() {
    let ui = gallery(Some(ScrollMetrics::new(GUTTER, false)));
    let mut overflowing = 0;
    for (&scroll, w) in &ui.widgets {
        if w.kind != WidgetKind::Scroll || ui.is_hidden(scroll) {
            continue;
        }
        let (_, content_height) = w.scroll_content.expect("a scroll view has content");
        if content_height <= w.frame.height + 0.5 {
            continue;
        }
        overflowing += 1;
        let inner = w.frame.width - GUTTER;
        for &id in ui.widgets.keys() {
            let Some(frame) = in_scroll(&ui, id, scroll) else {
                continue;
            };
            // The visible edge: a label's frame stands out by its text
            // inset (its alignment inset) at every edge, the window's and a
            // viewport's alike (at 760pt on `main` "Stretch" ends at 722 in
            // a 720pt viewport), so the right edge checked is the frame's
            // less that inset.
            let widget = ui.widget(id);
            let inset = DefaultMetrics
                .control_metrics(widget.kind, widget.control_size)
                .alignment_insets
                .right;
            let right = frame.x + frame.width - inset;
            assert!(
                right <= inner + 0.5,
                "{:?} {id:?} ends at {right} past the viewport's inner width {inner} \
                 (scroll {scroll:?} {:?})",
                widget.kind,
                w.frame
            );
        }
    }
    assert!(
        overflowing > 0,
        "the gallery at 760 x 560 scrolls (otherwise this checks nothing)"
    );
}

#[test]
fn overlay_scroll_bars_or_a_zero_gutter_move_nothing() {
    let reference = frames(&gallery(None));
    for metrics in [
        ScrollMetrics::OVERLAY,
        ScrollMetrics::new(0.0, false),
        ScrollMetrics::new(GUTTER, true),
    ] {
        assert_eq!(frames(&gallery(Some(metrics))), reference, "{metrics:?}");
    }
}

#[test]
fn replacing_scroll_metrics_resets_the_gutter_without_a_resize() {
    let mut ui = gallery(Some(ScrollMetrics::OVERLAY));
    let full = frames(&ui);
    let legacy = ScrollMetrics::new(GUTTER, false);
    let narrow = frames(&gallery(Some(legacy)));
    assert_ne!(full, narrow);
    for (metrics, expected) in [(legacy, narrow), (ScrollMetrics::OVERLAY, full)] {
        ui.core().set_metrics(Scrollbars(metrics));
        ui.apply_mutations(ui.core().flush());
        assert_eq!(frames(&ui), expected, "{metrics:?}");
    }
}

/// The driver installs a new style after both cores have built the
/// window. The next click flushes its layout before the comparison.
#[test]
fn a_running_reference_follows_the_drivers_scroll_style() {
    use aluminium_core::inspect::NativeAction;
    use aluminium_core::prelude::*;
    use aluminium_testkit::{DriverTarget, HeadlessDriver, Locator, ScenarioTarget};

    let app = || {
        App::new().window(
            Window::new("Scroll", || {
                Scroll::new(
                    Column::new()
                        .padding(16.0)
                        .child(Button::new("Jump"))
                        .child(Spacer::fixed(2000.0)),
                )
                .into()
            })
            .size(420.0, 640.0),
        )
    };
    // The replacement also reports macOS. The shadow must keep the
    // original platform and take only the new scroll metrics.
    let driver = HeadlessDriver::on_platform(
        app(),
        aluminium_core::headless::headless_capabilities(),
        Platform::Windows,
    );
    let mut target = DriverTarget::new(driver, app());
    let jump = Locator::from("Jump").resolve(&target.tree()).unwrap();
    for (style, width) in [
        (ScrollMetrics::new(GUTTER, false), 371.0),
        (ScrollMetrics::OVERLAY, 388.0),
    ] {
        target.driver.ui().core().set_metrics(Scrollbars(style));
        target.perform(jump, &NativeAction::Click).unwrap();
        let problems = target.tree().problems;
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(target.shadow.ui.widget(jump).frame.width, width);
        assert_eq!(
            target.shadow.ui.core().metrics().platform(),
            Platform::Windows
        );
    }
}
