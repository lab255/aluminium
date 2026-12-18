//! A backend's measurer and metrics reach nodes that already exist: an ops
//! client's first batch (applied before `run`), and a running UI handed new
//! metrics after `init` (a theme change).

use aluminium_core::headless::{headless_capabilities, HeadlessUi};
use aluminium_core::protocol::{
    ControlSize, HeuristicMeasurer, Mutation, Prop, ScrollBars, Size, TextMeasurer, TextStyle,
    WidgetKind,
};
use aluminium_core::tree::{NodeId, NodeKind, Op, WindowOptions};
use aluminium_core::{
    App, Appearance, ControlMetrics, DefaultMetrics, PlatformMetrics, Rgba, SystemColor, UiCore,
    WindowId,
};

/// The heuristic measurer with a classic (Win32-style) scrollbar gutter.
struct Gutter(f32);

impl TextMeasurer for Gutter {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        HeuristicMeasurer.measure(text, style, max_width)
    }
    fn scrollbar_inset(&self) -> f32 {
        self.0
    }
}

/// A measurer as Win32's: overlay scroll bars by default (no gutter), an
/// 18-pt gutter for `ScrollBars::Classic`.
struct OverlayByDefault;

impl TextMeasurer for OverlayByDefault {
    fn measure(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Size {
        HeuristicMeasurer.measure(text, style, max_width)
    }
    fn scrollbar_inset_for(&self, bars: ScrollBars) -> f32 {
        if bars == ScrollBars::Classic {
            18.0
        } else {
            0.0
        }
    }
}

/// The default metrics with wider button chrome.
struct WideButtons;

impl PlatformMetrics for WideButtons {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        let mut metrics = DefaultMetrics.control_metrics(kind, size);
        if kind == WidgetKind::Button {
            metrics.chrome.width += 40.0;
            metrics.chrome.height += 10.0;
        }
        metrics
    }
    fn body_font(&self) -> TextStyle {
        DefaultMetrics.body_font()
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
}

fn window(root: u64, width: f32, height: f32) -> Op {
    let mut options = WindowOptions::new("t");
    options.width = width;
    options.height = height;
    Op::OpenWindow {
        window: WindowId(1),
        options,
        root: NodeId(root),
    }
}

fn create(id: u64, kind: NodeKind) -> Op {
    Op::CreateNode {
        id: NodeId(id),
        kind,
    }
}

fn insert(parent: u64, child: u64) -> Op {
    Op::InsertChild {
        parent: NodeId(parent),
        child: NodeId(child),
        before: None,
    }
}

#[test]
fn a_client_scroll_prepared_before_the_measurer_reserves_its_gutter() {
    // The client's first batch is applied before the backend installs its
    // measurer, as a script's or a C host's is before `run`.
    let core = UiCore::new(App::new());
    core.apply_ops(&[
        create(1, NodeKind::Column),
        create(2, NodeKind::Scroll),
        create(3, NodeKind::Surface),
        insert(2, 3),
        insert(1, 2),
        window(1, 200.0, 200.0),
    ])
    .unwrap();
    core.set_measurer(Gutter(18.0));
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    let scroll = ui.only(WidgetKind::Scroll);
    let content = ui.only(WidgetKind::Surface);
    assert_eq!(ui.widget(scroll).frame.width, 200.0);
    assert_eq!(
        ui.widget(content).frame.width,
        182.0,
        "the content sits beside the 18-pt gutter, as a Rust app's does"
    );
}

/// Phase 5d-1: a scroll view's `ScrollBars` decides its gutter: none for
/// the default overlay bars, the classic bar's for `Classic`, and a change
/// lays the content out again.
#[test]
fn a_classic_scroll_bar_reserves_its_gutter_and_overlay_none() {
    let core = UiCore::new(App::new());
    core.set_measurer(OverlayByDefault);
    core.apply_ops(&[
        create(1, NodeKind::Column),
        create(2, NodeKind::Scroll),
        create(3, NodeKind::Surface),
        insert(2, 3),
        insert(1, 2),
        window(1, 200.0, 200.0),
    ])
    .unwrap();
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    let content = ui.only(WidgetKind::Surface);
    assert_eq!(ui.widget(content).frame.width, 200.0, "overlay: no gutter");
    let set = |ui: &mut HeadlessUi, bars| {
        ui.core()
            .apply_ops(&[Op::SetProp {
                id: NodeId(2),
                prop: Prop::ScrollBars(bars),
            }])
            .unwrap();
        let batch = ui.core().flush();
        ui.apply_mutations(batch);
    };
    set(&mut ui, ScrollBars::Classic);
    assert_eq!(ui.widget(content).frame.width, 182.0, "classic: the gutter");
    set(&mut ui, ScrollBars::Overlay);
    assert_eq!(ui.widget(content).frame.width, 200.0, "back to overlay");
}

/// A presentation from a later protocol (an unknown tag) is `Auto` in the
/// headless backend, as in a real one: the effective value is recorded,
/// not the unknown one, and the view keeps Auto's gutter (none here).
#[test]
fn the_headless_backend_reads_an_unknown_presentation_as_auto() {
    let core = UiCore::new(App::new());
    core.set_measurer(OverlayByDefault);
    core.apply_ops(&[
        create(1, NodeKind::Column),
        create(2, NodeKind::Scroll),
        create(3, NodeKind::Surface),
        insert(2, 3),
        insert(1, 2),
        window(1, 200.0, 200.0),
        Op::SetProp {
            id: NodeId(2),
            prop: Prop::ScrollBars(ScrollBars::Unknown),
        },
    ])
    .unwrap();
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    let scroll = ui.only(WidgetKind::Scroll);
    assert_eq!(ui.widget(scroll).chrome.scroll_bars, ScrollBars::Auto);
    let content = ui.only(WidgetKind::Surface);
    assert_eq!(ui.widget(content).frame.width, 200.0, "Auto's gutter: none");
}

/// The presentations a backend honours are queryable: `Auto` always,
/// `Overlay` and `Classic` with their capabilities; an unknown one is
/// `Auto`. The headless reference claims all three.
#[test]
fn a_backend_says_which_scroll_bar_presentations_it_honours() {
    let mut caps = aluminium_core::Capabilities::default();
    assert!(caps.honours_scroll_bars(ScrollBars::Auto));
    assert!(caps.honours_scroll_bars(ScrollBars::Unknown));
    assert!(!caps.honours_scroll_bars(ScrollBars::Overlay));
    assert!(!caps.honours_scroll_bars(ScrollBars::Classic));
    caps.classic_scroll_bars = true;
    assert!(caps.honours_scroll_bars(ScrollBars::Classic));
    assert!(!caps.honours_scroll_bars(ScrollBars::Overlay));
    let headless = headless_capabilities();
    assert!(headless.overlay_scroll_bars && headless.classic_scroll_bars);
    assert!(headless.text_area_scroll_bars_after_creation);
}

/// A Rust app's `Scroll::scroll_bars` follows a signal: the first value
/// is in the scroll view's Create, and a change re-lays the content.
#[test]
fn a_scroll_views_bars_follow_a_signal() {
    use aluminium_core::prelude::{signal, Scroll, Surface, Window};
    let bars = signal(ScrollBars::Classic);
    let app = App::new().window(
        Window::new("Bars", move || {
            Scroll::new(Surface::new().height(20.0))
                .scroll_bars(bars)
                .into()
        })
        .size(200.0, 200.0),
    );
    let core = UiCore::new(app);
    core.set_measurer(OverlayByDefault);
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    let scroll = ui.only(WidgetKind::Scroll);
    let content = ui.only(WidgetKind::Surface);
    assert_eq!(ui.widget(scroll).chrome.scroll_bars, ScrollBars::Classic);
    assert_eq!(ui.widget(content).frame.width, 182.0, "classic: the gutter");
    bars.set(ScrollBars::Overlay);
    let batch = ui.core().flush();
    ui.apply_mutations(batch);
    assert_eq!(ui.widget(scroll).chrome.scroll_bars, ScrollBars::Overlay);
    assert_eq!(ui.widget(content).frame.width, 200.0, "overlay: no gutter");
}

#[test]
fn new_metrics_after_init_grow_buttons_with_set_frame_only() {
    let core = UiCore::new(App::new());
    core.apply_ops(&[
        create(1, NodeKind::Column),
        create(2, NodeKind::Button),
        Op::SetProp {
            id: NodeId(2),
            prop: Prop::Text("Save".into()),
        },
        insert(1, 2),
        window(1, 300.0, 200.0),
    ])
    .unwrap();
    core.set_measurer(HeuristicMeasurer);
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    let button = ui.only(WidgetKind::Button);
    let before = ui.widget(button).frame;

    ui.core().set_metrics(WideButtons);
    let batch = ui.core().flush();
    assert!(
        batch
            .iter()
            .any(|m| matches!(m, Mutation::SetFrame { id, .. } if *id == button)),
        "the button moved: {batch:?}"
    );
    assert!(
        batch.iter().all(|m| matches!(m, Mutation::SetFrame { .. })),
        "only frames change: {batch:?}"
    );
    ui.apply_mutations(batch);
    let after = ui.widget(button).frame;
    assert_eq!(
        after.height,
        before.height + 10.0,
        "{before:?} -> {after:?}"
    );
}
