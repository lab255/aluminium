//! The layout primitives under each starting layout table.

use super::*;
use crate::headless::HeadlessUi;
use crate::protocol::Rect;
use crate::style::{Align, Justify};
use crate::theme::{Insets, LayoutMetrics, Length, Space, TextRole, Theme};
use crate::view::{Button, Column, ElementBuilder, Scroll, Surface, Text, View};
use crate::{App, ThemeScope, Window};

type Table = (&'static str, fn() -> LayoutMetrics);

const TABLES: [Table; 3] = [
    ("macos", LayoutMetrics::macos),
    ("windows", LayoutMetrics::windows),
    ("gnome", LayoutMetrics::gnome),
];

fn run(layout: LayoutMetrics, w: f32, h: f32, view: impl Fn() -> View + 'static) -> HeadlessUi {
    HeadlessUi::new(
        App::new()
            .window(Window::new("t", view).size(w, h))
            .theme(Theme::system().with_layout(layout)),
    )
}

fn frame(ui: &HeadlessUi, text: &str) -> Rect {
    ui.widget(
        ui.find_by_text(text)
            .unwrap_or_else(|| panic!("no {text:?}")),
    )
    .frame
}

/// The frame relative to the window, through any scroll view.
fn window_frame(ui: &HeadlessUi, text: &str) -> Rect {
    ui.absolute_frame(
        ui.find_by_text(text)
            .unwrap_or_else(|| panic!("no {text:?}")),
    )
}

/// The visible part of a widget's frame: its alignment rect under
/// `DefaultMetrics` (WS-9 Phase B aligns these in the primitives).
fn alignment_rect(ui: &HeadlessUi, text: &str) -> Rect {
    use crate::metrics::{DefaultMetrics, PlatformMetrics};
    use crate::protocol::ControlSize;
    let id = ui
        .find_by_text(text)
        .unwrap_or_else(|| panic!("no {text:?}"));
    let w = ui.widget(id);
    let i = DefaultMetrics
        .control_metrics(w.kind, ControlSize::Regular)
        .alignment_insets;
    let f = ui.absolute_frame(id);
    Rect {
        x: f.x + i.left,
        y: f.y + i.top,
        width: f.width - i.left - i.right,
        height: f.height - i.top - i.bottom,
    }
}

#[test]
fn stacks_space_children_by_the_control_gap() {
    for (name, table) in TABLES {
        let layout = table();
        let ui = run(layout, 400.0, 300.0, || {
            VStack::new()
                .child(Text::new("a"))
                .child(HStack::new().child(Text::new("b")).child(Button::new("c")))
                .into()
        });
        let (a, b, c) = (frame(&ui, "a"), frame(&ui, "b"), frame(&ui, "c"));
        // The button is the row's tallest child, so its top is the row's.
        assert_eq!(c.y - (a.y + a.height), layout.control, "{name}: VStack gap");
        // Between visible edges: the label's text, not its frame, ends the
        // gap before the button (phase 5b-7).
        let text = alignment_rect(&ui, "b");
        assert_eq!(
            c.x - (text.x + text.width),
            layout.control,
            "{name}: HStack gap"
        );
        // An HStack centres its children on the cross axis.
        assert_eq!(b.y + b.height / 2.0, c.y + c.height / 2.0, "{name}");
    }
}

/// The visible part of the widget tagged `id` (its test id).
fn visible_of(ui: &HeadlessUi, id: &str) -> Rect {
    use crate::metrics::{DefaultMetrics, PlatformMetrics};
    use crate::protocol::ControlSize;
    let id = ui
        .find_by_test_id(id)
        .unwrap_or_else(|| panic!("no {id:?}"));
    let i = DefaultMetrics
        .control_metrics(ui.widget(id).kind, ControlSize::Regular)
        .alignment_insets;
    let f = ui.absolute_frame(id);
    Rect::new(
        f.x + i.left,
        f.y + i.top,
        f.width - i.left - i.right,
        f.height - i.top - i.bottom,
    )
}

/// Phase 5b-7 (item 2, part A): an `HStack` spaces its children by their
/// visible edges, as Auto Layout does: a label beside a control is
/// exactly the gap away by its text, whichever comes first; a checkbox
/// with its own text and an icon before a label, too. An explicit gap is
/// measured the same way.
#[test]
fn rows_space_their_children_by_visible_edges() {
    use crate::protocol::Icon;
    use crate::view::{Checkbox, TextInput};
    for (name, table) in TABLES {
        let layout = table();
        let ui = run(layout, 600.0, 300.0, || {
            let icon: View = crate::view::icons::icon(Icon::ChevronRight)
                .a11y_label("More")
                .test_id("icon")
                .into();
            VStack::new()
                .child(
                    HStack::new()
                        .child(Text::new("Name").test_id("l1"))
                        .child(TextInput::new().test_id("f1")),
                )
                .child(
                    HStack::new()
                        .child(TextInput::new().test_id("f2"))
                        .child(Text::new("pt").test_id("l2")),
                )
                .child(
                    HStack::new()
                        .child(Checkbox::new("Remember me").test_id("c3"))
                        .child(Text::new("Help").test_id("l3")),
                )
                .child(
                    HStack::new()
                        .child(icon)
                        .child(Text::new("Next").test_id("l4")),
                )
                .child(
                    HStack::new()
                        .spacing(10.0)
                        .child(Text::new("Wide").test_id("l5"))
                        .child(Text::new("Gap").test_id("l6")),
                )
                .into()
        });
        let gap = |a: &str, b: &str| {
            let (a, b) = (visible_of(&ui, a), visible_of(&ui, b));
            b.x - (a.x + a.width)
        };
        assert_eq!(gap("l1", "f1"), layout.control, "{name}: label then field");
        assert_eq!(gap("f2", "l2"), layout.control, "{name}: field then label");
        assert_eq!(
            gap("c3", "l3"),
            layout.control,
            "{name}: checkbox then label"
        );
        assert_eq!(gap("icon", "l4"), layout.control, "{name}: icon then text");
        assert_eq!(gap("l5", "l6"), 10.0, "{name}: an explicit gap");
        // The row's own edges are its parent's to align: the first label's
        // text meets the column's edge.
        assert_eq!(visible_of(&ui, "l1").x, visible_of(&ui, "f2").x, "{name}");
    }
}

#[test]
fn stack_props_are_plain_data() {
    let stack = VStack::new().spacing(Space::Group).align(Align::Center);
    assert_eq!(stack.props.spacing, Length::from(Space::Group));
    assert_eq!(stack.props.align, Some(Align::Center));
    assert_eq!(StackProps::vertical().align, None);
    // WS-9 Phase B: an HStack aligns first baselines by default.
    assert_eq!(StackProps::horizontal().align, Some(Align::Baseline));
    let mut props = StackProps::vertical();
    props.justify = Some(Justify::End);
    props.grow = true;
    let ui = run(LayoutMetrics::macos(), 200.0, 200.0, move || {
        Column::new()
            .child(VStack::with_props(props).child(Text::new("end")))
            .into()
    });
    let end = frame(&ui, "end");
    assert_eq!(end.y + end.height, 200.0, "grew, then packed at the end");
}

#[test]
fn an_inset_pads_by_a_space() {
    for (name, table) in TABLES {
        let layout = table();
        let ui = run(layout, 300.0, 200.0, || {
            VStack::new()
                .spacing(0.0)
                .child(Inset::new(Text::new("md")))
                .child(Inset::new(Text::new("row")).insets(Insets::ROW))
                .into()
        });
        let md = frame(&ui, "md");
        let spacing = Theme::system().metrics.spacing.md;
        assert_eq!((md.x, md.y), (spacing, spacing), "{name}");
        let row = frame(&ui, "row");
        assert_eq!(row.x, layout.row_inset_horizontal, "{name}");
        assert_eq!(
            row.y,
            md.y + md.height + spacing + layout.row_inset_vertical,
            "{name}"
        );
    }
    assert_eq!(InsetProps::default().insets, Insets::all(Space::Md));
}

#[test]
fn a_page_fills_and_keeps_the_window_margin() {
    for (name, table) in TABLES {
        let layout = table();
        let ui = run(layout, 500.0, 400.0, || {
            Page::new()
                .child(Text::new("first"))
                .child(Scroll::new(Column::new()).grow().test_id("list"))
                .child(Text::new("last"))
                .into()
        });
        let m = layout.window_margin;
        // WS-9 Phase D: the block margin above and below.
        let block = layout.window_margin_block;
        // The label's text, not its frame, is the margin from the edge
        // (its frame hangs 2pt outside on each side since Phase B).
        let first = alignment_rect(&ui, "first");
        assert_eq!((first.x, first.y), (m, block), "{name}");
        assert_eq!(first.width, 500.0 - 2.0 * m, "{name}");
        let last = frame(&ui, "last");
        assert_eq!(last.y + last.height, 400.0 - block, "{name}: at the bottom");
        // The page's own scroll view holds the list's.
        let scroll = ui.widget(ui.find_by_test_id("list").expect("list")).frame;
        assert!(scroll.height > 0.0, "{name}: the scroll gets the room");
        assert_eq!(scroll.y - (first.y + first.height), layout.control);
    }
}

/// A scroll view of which the app says nothing takes what the rest of a page
/// leaves, as one that grows does, however much is in it; and with a height it
/// has that.
#[test]
fn a_scroll_view_in_a_page_takes_the_rest_or_its_height() {
    let shown = |said: fn(Scroll) -> Scroll| {
        let ui = run(LayoutMetrics::macos(), 500.0, 400.0, move || {
            let tall = Surface::new().width(50.0).height(2000.0);
            Page::new()
                .child(Text::new("first"))
                .child(said(Scroll::new(tall)).test_id("list"))
                .child(Surface::new().height(60.0).child(Text::new("last")))
                .into()
        });
        // It could give way, and does not have to.
        let below = ui.widgets.values().filter(|w| w.frame.height == 60.0);
        assert_eq!(below.count(), 1);
        let list = ui.widget(ui.find_by_test_id("list").unwrap()).frame;
        (frame(&ui, "first"), list, frame(&ui, "last"))
    };
    let rest = shown(|s| s);
    assert_eq!(rest, shown(|s| s.grow()));
    assert!(rest.1.height > 200.0, "{rest:?}");
    let sized = shown(|s| s.height(120.0));
    assert_eq!(sized.1.height, 120.0);
    assert_eq!(sized.0.height, rest.0.height);
}

/// The same where the page has to build a component to find the scroll view, and
/// scrolls itself: what is in the view does not make the page longer.
#[test]
fn a_scroll_view_that_a_component_builds_takes_the_rest_of_a_page() {
    let shown = |said: fn(Scroll) -> Scroll| {
        let ui = run(LayoutMetrics::macos(), 500.0, 400.0, move || {
            let tall = Surface::new().width(50.0).height(2000.0);
            let list = said(Scroll::new(tall)).test_id("list");
            Page::new()
                .child(Text::new("first"))
                .child(ThemeScope::modify(|_| {}, list))
                .child(Text::new("last"))
                .into()
        });
        let list = ui.widget(ui.find_by_test_id("list").unwrap()).frame;
        (frame(&ui, "first"), list, frame(&ui, "last"))
    };
    let rest = shown(|s| s);
    assert_eq!(rest, shown(|s| s.grow()));
    assert!((250.0..400.0).contains(&rest.1.height), "{rest:?}");
    assert_eq!(shown(|s| s.height(120.0)).1.height, 120.0);
}

#[test]
fn a_page_inside_a_container_fills_it_and_follows_a_theme_scope() {
    let ui = run(LayoutMetrics::macos(), 400.0, 300.0, || {
        Column::new()
            .child(Text::new("header"))
            .child(ThemeScope::modify(
                |t| t.layout = LayoutMetrics::windows(),
                Page::new()
                    .spacing(Space::Related)
                    .child(Text::new("in"))
                    .child(Text::new("next")),
            ))
            .into()
    });
    // Since Phase B the page scrolls (none of its children is a Scroll), so
    // its labels are measured from the window, and their text (alignment
    // rect) is what keeps the margin.
    let header = window_frame(&ui, "header");
    let inside = alignment_rect(&ui, "in");
    // The Windows margin and related gap, under the scope only.
    assert_eq!(inside.x, 24.0);
    assert_eq!(inside.y, header.y + header.height + 24.0);
    let next = alignment_rect(&ui, "next");
    assert_eq!(
        next.y - (inside.y + inside.height),
        LayoutMetrics::windows().related
    );
    assert_eq!(
        PageProps::default().margin,
        Insets::symmetric(Space::WindowMargin, Space::WindowMarginBlock)
    );
    assert_eq!(PageProps::default().margin, Insets::PAGE);
}

/// First baselines from the Phase A API: a control's text inset plus its
/// font's ascent. Phase A's `HStack` centred its children, so a label at
/// 13pt and a button at 22pt had baselines about 3pt apart; since Phase B
/// it aligns them, to within half a point (frames are snapped to whole
/// points at scale 1).
#[test]
fn first_baselines_in_a_mixed_font_hstack() {
    use crate::metrics::{DefaultMetrics, PlatformMetrics};
    use crate::protocol::{ControlSize, HeuristicMeasurer, TextMeasurer, TextStyle, WidgetKind};
    let ui = run(LayoutMetrics::macos(), 400.0, 300.0, || {
        HStack::new()
            .child(Text::new("small"))
            .child(Button::new("big").font_size(22.0))
            .into()
    });
    let measurer = HeuristicMeasurer;
    let body = TextStyle::default();
    let big = TextStyle {
        size: 22.0,
        ..TextStyle::default()
    };
    let baseline = |text: &str, kind: WidgetKind, style: &TextStyle| {
        let inset = DefaultMetrics.control_metrics(kind, ControlSize::Regular);
        let font = measurer.font_metrics(style);
        frame(&ui, text).y + inset.first_baseline(&font).expect("a text inset")
    };
    let small = baseline("small", WidgetKind::Label, &body);
    let large = baseline("big", WidgetKind::Button, &big);
    // Label: no inset. Its text box is its frame.
    let label = frame(&ui, "small");
    let font = measurer.font_metrics(&body);
    assert_eq!(small, label.y + font.ascent);
    // Button: 4pt inset above a 22pt line.
    let button = frame(&ui, "big");
    assert_eq!(large, button.y + 4.0 + 22.0 * 0.95);
    assert!(
        (large - small).abs() <= 0.5,
        "aligned since Phase B: {small} vs {large}"
    );
    // The button is the taller child, so it sits at the top and the label
    // moves down to meet it.
    assert_eq!(button.y, 0.0);
    assert!(label.y > 0.0);
    // The default font metrics add up to the measured line height.
    for style in [body, big] {
        let f = measurer.font_metrics(&style);
        let line = measurer.measure("", &style, None).height;
        assert!((f.ascent + f.descent + f.line_gap - line).abs() < 1e-4);
    }
}

// ---------------------------------------------------------------------
// WS-9 Phase B: layout semantics.
// ---------------------------------------------------------------------

use crate::metrics::{ContentPlacement, ControlMetrics, DefaultMetrics, PlatformMetrics};
use crate::protocol::{
    Appearance, ControlSize, HeuristicMeasurer, Rgba, SystemColor, TextMeasurer, TextStyle,
    WidgetKind,
};
use crate::view::{Checkbox, Row, Select, TextInput};

/// Frames are snapped to whole device pixels, so each control's baseline
/// can land up to half a pixel from the ideal line: two controls' differ
/// by at most one pixel (the polish spec's `baselines_align` tolerance).
const PIXEL: f32 = 1.0;

/// A widget's first baseline in window coordinates, from its frame, the
/// `DefaultMetrics` text inset and content placement, and the heuristic
/// font: what a native control draws, computed independently of the
/// layout pass.
fn first_baseline(ui: &HeadlessUi, text: &str, font_size: f32) -> f32 {
    let id = ui
        .find_by_text(text)
        .unwrap_or_else(|| panic!("no {text:?}"));
    baseline_of(ui, id, font_size)
}

/// The first baseline of the widget with a test id (a text field).
fn baseline_by_test_id(ui: &HeadlessUi, test_id: &str, font_size: f32) -> f32 {
    let id = ui
        .find_by_test_id(test_id)
        .unwrap_or_else(|| panic!("no {test_id:?}"));
    baseline_of(ui, id, font_size)
}

fn baseline_of(ui: &HeadlessUi, id: crate::protocol::WidgetId, font_size: f32) -> f32 {
    let w = ui.widget(id);
    let frame = ui.absolute_frame(id);
    let m = DefaultMetrics.control_metrics(w.kind, ControlSize::Regular);
    let style = TextStyle {
        size: font_size,
        ..TextStyle::default()
    };
    let line = HeuristicMeasurer.measure("", &style, None).height;
    // The control's natural height: one line plus its vertical chrome, or
    // its default height (text fields).
    let natural = m
        .default_height_for(font_size, 13.0)
        .unwrap_or(line + m.chrome.height);
    let font = HeuristicMeasurer.font_metrics(&style);
    frame.y
        + m.first_baseline_in(frame.height, natural, &font)
            .expect("a text control")
}

#[track_caller]
fn assert_baselines_meet(ui: &HeadlessUi, texts: &[(&str, f32)], within: f32) {
    let baselines: Vec<f32> = texts
        .iter()
        .map(|(t, size)| first_baseline(ui, t, *size))
        .collect();
    let (lo, hi) = baselines
        .iter()
        .fold((f32::MAX, f32::MIN), |(lo, hi), b| (lo.min(*b), hi.max(*b)));
    assert!(
        hi - lo <= within,
        "baselines {baselines:?} of {texts:?} differ by {}",
        hi - lo
    );
}

/// Acceptance: a label, a text field and a button in an `HStack` share a
/// first baseline, under every layout table, at mixed fonts, and when a
/// control is stretched taller than its content (a button centres its
/// title, so its baseline moves with its frame: review item 2).
#[test]
fn a_label_a_field_and_a_button_in_an_hstack_share_a_first_baseline() {
    for (name, table) in TABLES {
        let ui = run(table(), 600.0, 300.0, || {
            HStack::new()
                .child(Text::new("Name"))
                .child(TextInput::new().test_id("field"))
                .child(Button::new("Save"))
                .into()
        });
        // Frames are snapped to whole points at scale 1.
        let field_baseline = baseline_by_test_id(&ui, "field", 13.0);
        assert_baselines_meet(&ui, &[("Name", 13.0), ("Save", 13.0)], PIXEL);
        let label = first_baseline(&ui, "Name", 13.0);
        assert!((label - field_baseline).abs() <= PIXEL, "{name}: field");
    }
    let ui = run(LayoutMetrics::macos(), 600.0, 300.0, || {
        HStack::new()
            .child(Text::new("small"))
            .child(Text::new("Title").font_size(28.0))
            .child(Button::new("tall").height(64.0))
            .child(Checkbox::new("check"))
            .child(Select::new(["option"]))
            .into()
    });
    assert_baselines_meet(
        &ui,
        &[
            ("small", 13.0),
            ("Title", 28.0),
            ("tall", 13.0),
            ("check", 13.0),
        ],
        PIXEL,
    );
    // The 64pt button draws its title 20pt (half its extra height) lower
    // than a natural-height one would; the label follows it, not its
    // frame's top.
    let tall = ui.absolute_frame(ui.find_by_text("tall").unwrap());
    assert_eq!(tall.height, 64.0);
    let small = ui.absolute_frame(ui.find_by_text("small").unwrap());
    assert!(small.y > tall.y + 20.0, "{small:?} vs {tall:?}");
    // At 2× the device pixel is half a point, and so is the tolerance.
    let mut ui = ui;
    ui.set_scale(crate::WindowId(1), 2.0);
    assert_baselines_meet(
        &ui,
        &[
            ("small", 13.0),
            ("Title", 28.0),
            ("tall", 13.0),
            ("check", 13.0),
        ],
        PIXEL / 2.0,
    );
}

/// A row's baseline is its children's even when they are nested: a
/// `VStack`'s first baseline is its first child's.
#[test]
fn a_nested_stack_aligns_by_its_first_childs_baseline() {
    let ui = run(LayoutMetrics::macos(), 600.0, 300.0, || {
        HStack::new()
            .child(
                VStack::new()
                    .child(Text::new("first").font_size(24.0))
                    .child(Text::new("second")),
            )
            .child(Button::new("Go"))
            .into()
    });
    assert_baselines_meet(&ui, &[("first", 24.0), ("Go", 13.0)], PIXEL);
}

/// `Align::Baseline` works on a raw `Row` too, and a child can opt out
/// with its own alignment.
#[test]
fn a_raw_row_aligns_baselines_and_a_child_can_opt_out() {
    let ui = run(LayoutMetrics::macos(), 600.0, 300.0, || {
        Row::new()
            .align(Align::Baseline)
            .child(Text::new("big").font_size(30.0))
            .child(Button::new("b"))
            .child(Text::new("top").align_self(Align::Start))
            .into()
    });
    assert_baselines_meet(&ui, &[("big", 30.0), ("b", 13.0)], PIXEL);
    assert_eq!(frame(&ui, "top").y, 0.0, "align_self opts out");
}

/// Switching a row from baseline to centre alignment drops every margin
/// the baseline pass added: nothing stale is left on the children.
#[test]
fn leaving_baseline_alignment_leaves_no_margin_behind() {
    use crate::reactive::signal;
    let baseline = signal(true);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        crate::view::Dyn::new(move || {
            let align = if baseline.get() {
                Align::Baseline
            } else {
                Align::Start
            };
            Row::new()
                .align(align)
                .child(Text::new("big").font_size(30.0))
                .child(Text::new("small"))
                .into()
        })
        .into()
    })));
    assert!(frame(&ui, "small").y > 0.0);
    baseline.set(false);
    ui.flush();
    assert_eq!(frame(&ui, "small").y, 0.0);
    assert_eq!(frame(&ui, "big").y, 0.0);
}

/// Acceptance: a label, a field and a button in a `VStack` share an
/// alignment-rect leading edge. With `DefaultMetrics` the label's text is
/// 2pt inside its frame; with metrics that give the button a bezel
/// overhang, the button's frame hangs out by that much instead.
#[test]
fn a_label_a_field_and_a_button_in_a_vstack_share_a_leading_edge() {
    fn view() -> View {
        VStack::new()
            .align(Align::Start)
            .child(Text::new("Name"))
            .child(TextInput::new().test_id("field"))
            .child(Button::new("Save"))
            .into()
    }
    let ui = run(LayoutMetrics::macos(), 400.0, 300.0, view);
    let field = ui.absolute_frame(ui.find_by_test_id("field").unwrap());
    assert_eq!(alignment_rect(&ui, "Name").x, field.x);
    assert_eq!(alignment_rect(&ui, "Save").x, field.x);
    assert_eq!(frame(&ui, "Name").x, field.x - 2.0, "the frame hangs out");

    struct Overhang;
    impl PlatformMetrics for Overhang {
        fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
            let m = DefaultMetrics.control_metrics(kind, size);
            match kind {
                WidgetKind::Button => m.with_alignment_insets(crate::style::Edges {
                    left: 6.0,
                    top: 4.0,
                    right: 6.0,
                    bottom: 6.0,
                }),
                _ => m,
            }
        }
        fn body_font(&self) -> TextStyle {
            DefaultMetrics.body_font()
        }
        fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
            DefaultMetrics.system_color(color, appearance)
        }
    }
    let ui = Native::new(view, Overhang);
    let field = ui.get("field").frame;
    assert_eq!(ui.get("Save").frame.x + 6.0, field.x);
    assert_eq!(ui.get("Name").frame.x + 2.0, field.x);
    // Stretched (the default), the visible edges meet on both sides.
    let ui = Native::new(
        || {
            VStack::new()
                .child(Text::new("Name"))
                .child(Button::new("Save"))
                .into()
        },
        Overhang,
    );
    let (label, button) = (ui.get("Name").frame, ui.get("Save").frame);
    assert_eq!(label.x + 2.0, button.x + 6.0);
    assert_eq!(
        label.x + label.width - 2.0,
        button.x + button.width - 6.0,
        "trailing edges"
    );
}

/// Raw flexbox is unchanged: a `Column` aligns frames, not visible edges.
#[test]
fn a_raw_column_still_aligns_frames() {
    let ui = run(LayoutMetrics::macos(), 400.0, 300.0, || {
        Column::new()
            .align(Align::Start)
            .child(Text::new("Name"))
            .child(Button::new("Save"))
            .into()
    });
    assert_eq!(frame(&ui, "Name").x, 0.0);
    assert_eq!(frame(&ui, "Save").x, 0.0);
}

/// Acceptance: in a two-column `Grid` the first column is as wide as its
/// widest label: every control starts one column gap after the widest
/// label's visible trailing edge, labels are end-aligned in it, and each
/// row shares a first baseline. Gaps are the theme's.
#[test]
fn in_a_two_column_grid_the_first_column_is_as_wide_as_its_widest_label() {
    for (name, table) in TABLES {
        let layout = table();
        let ui = run(layout, 600.0, 300.0, || {
            Grid::new()
                .columns([GridColumn::fit().align(Align::End), GridColumn::fill()])
                .row([
                    GridItem::new(Text::new("Name:")),
                    GridItem::new(TextInput::new().test_id("a")),
                ])
                .row([
                    GridItem::new(Text::new("Email address:")),
                    GridItem::new(TextInput::new().test_id("b")),
                ])
                .row([
                    GridItem::new(Text::new("Role:")),
                    GridItem::new(Button::new("Choose")),
                ])
                .into()
        });
        let labels = ["Name:", "Email address:", "Role:"].map(|t| alignment_rect(&ui, t));
        let widest = labels
            .iter()
            .max_by(|a, b| a.width.total_cmp(&b.width))
            .unwrap();
        assert_eq!(widest.x, 0.0, "{name}: the widest label starts the column");
        let column_end = widest.x + widest.width;
        for label in &labels {
            assert_eq!(label.x + label.width, column_end, "{name}: end-aligned");
        }
        let a = ui.absolute_frame(ui.find_by_test_id("a").unwrap());
        let b = ui.absolute_frame(ui.find_by_test_id("b").unwrap());
        // A default field in a stretching fill column fills it (review
        // minor): it ends at the grid's trailing edge, the window's.
        assert_eq!(a.x + a.width, 600.0, "{name}: the field fills its column");
        let choose = frame(&ui, "Choose");
        for x in [a.x, b.x, choose.x] {
            assert_eq!(
                x,
                column_end + layout.control,
                "{name}: shared leading edge"
            );
        }
        // Row gap is the theme's control gap.
        assert_eq!(b.y - (a.y + a.height), layout.control, "{name}: row gap");
        // Each label shares its control's first baseline.
        for (label, field) in [("Name:", "a"), ("Email address:", "b")] {
            let l = first_baseline(&ui, label, 13.0);
            let f = baseline_by_test_id(&ui, field, 13.0);
            assert!((l - f).abs() <= PIXEL, "{name}: {label}");
        }
        assert_baselines_meet(&ui, &[("Role:", 13.0), ("Choose", 13.0)], PIXEL);
    }
}

/// A cell can span columns and override its column's alignment, and the
/// grid's gaps are tokens that follow a scoped theme.
#[test]
fn grid_cells_span_and_align_and_gaps_follow_the_theme() {
    let ui = run(LayoutMetrics::macos(), 400.0, 300.0, || {
        ThemeScope::modify(
            |t| t.layout = LayoutMetrics::gnome(),
            Grid::new()
                .row([GridItem::new(Text::new("a")), GridItem::new(Text::new("b"))])
                .row([GridItem::new(Text::new("wide")).span(2).justify(Align::End)]),
        )
        .into()
    });
    let (a, b, wide) = (
        alignment_rect(&ui, "a"),
        alignment_rect(&ui, "b"),
        alignment_rect(&ui, "wide"),
    );
    assert_eq!(b.x - (a.x + a.width), LayoutMetrics::gnome().control);
    assert_eq!(wide.x + wide.width, 400.0, "spans both, end-aligned");
    assert_eq!(wide.y - (a.y + a.height), LayoutMetrics::gnome().control);
    assert_eq!(GridProps::default().columns.len(), 2);
}

/// A cell can span rows: it covers them from its row down, behind the
/// cells the rows below place over it, and stays out of their baseline
/// alignment, so the rows lay out exactly as they would without it.
#[test]
fn a_grid_cell_can_span_rows_behind_their_cells() {
    use crate::view::Surface;
    let grid = |background: Option<Align>| {
        move || -> View {
            let mut first = vec![GridItem::new(Text::new("a")), GridItem::new(Text::new("b"))];
            if let Some(align) = background {
                // A cell whose first baseline is low: in the first row's
                // baseline alignment it would move the row down.
                let mut item = GridItem::new(
                    Surface::new()
                        .test_id("bg")
                        .padding(30.0)
                        .child(Text::new("1\n2\n3\n4").wrap()),
                )
                .span(2)
                .row_span(2)
                .behind()
                .justify(Align::Stretch);
                if align != Align::Baseline {
                    item = item.align(align);
                }
                first.insert(0, item);
            }
            Grid::new()
                .row(first)
                .row([
                    GridItem::new(Text::new("c")),
                    GridItem::new(Button::new("d")),
                ])
                .row([GridItem::new(Text::new("e"))])
                .into()
        }
    };
    let plain = run(LayoutMetrics::macos(), 400.0, 300.0, grid(None));
    let baseline = run(
        LayoutMetrics::macos(),
        400.0,
        300.0,
        grid(Some(Align::Baseline)),
    );
    for text in ["a", "b"] {
        assert_eq!(
            frame(&baseline, text),
            frame(&plain, text),
            "{text}: out of the baseline"
        );
    }
    let ui = run(
        LayoutMetrics::macos(),
        400.0,
        300.0,
        grid(Some(Align::Stretch)),
    );
    for text in ["a", "b"] {
        assert_eq!(
            frame(&ui, text),
            frame(&plain, text),
            "{text} is where it was"
        );
    }
    let bg = ui.widget(ui.find_by_test_id("bg").expect("the background"));
    assert!(bg.chrome.backdrop, "a surface behind is a backdrop");
    assert!(bg.a11y_hidden, "hidden from assistive technology");
    let (a, c, e) = (frame(&ui, "a"), frame(&ui, "c"), frame(&ui, "e"));
    let d = ui.widget(ui.find_by_text("d").expect("d")).frame;
    assert_eq!(bg.frame.x, 0.0, "from the grid's leading edge");
    assert_eq!(bg.frame.x + bg.frame.width, 400.0, "to the last");
    assert!(
        bg.frame.y <= a.y && bg.frame.y <= c.y.min(d.y),
        "from the first row"
    );
    let second_row_bottom = (c.y + c.height).max(d.y + d.height);
    assert!(
        bg.frame.y + bg.frame.height >= second_row_bottom,
        "over the second row"
    );
    assert!(bg.frame.y + bg.frame.height <= e.y, "not the third");
    assert!(
        ui.widget(ui.find_by_text("a").unwrap()).order > bg.order,
        "the rows' cells come after it, drawn above"
    );
}

/// Acceptance: a `Page` wider than `content_max_width` centres its content
/// at that width; without a maximum (macOS) the content takes the width.
#[test]
fn a_wide_page_centres_its_content_at_the_maximum_width() {
    for (name, table) in TABLES {
        let layout = table();
        let ui = run(layout, 1400.0, 400.0, || {
            Page::new().child(Text::new("content")).into()
        });
        let content = alignment_rect(&ui, "content");
        let m = layout.window_margin;
        match layout.content_max_width {
            Some(max) => {
                assert_eq!(content.width, max, "{name}");
                assert_eq!(content.x, (1400.0 - max) / 2.0, "{name}: centred");
            }
            None => {
                assert_eq!(content.width, 1400.0 - 2.0 * m, "{name}");
                assert_eq!(content.x, m, "{name}");
            }
        }
        assert_eq!(content.y, layout.window_margin_block, "{name}");
    }
}

/// WS-9 Phase D: a `Full` page does not clamp its content; a `Readable`
/// one (the default) does, and both keep the block margin.
#[test]
fn a_full_page_does_not_clamp_its_content() {
    for (name, table) in TABLES {
        let layout = table();
        let ui = run(layout, 1400.0, 400.0, || {
            Page::new()
                .width(PageWidth::Full)
                .child(Text::new("content"))
                .into()
        });
        let content = alignment_rect(&ui, "content");
        let m = layout.window_margin;
        assert_eq!(content.width, 1400.0 - 2.0 * m, "{name}");
        assert_eq!(content.x, m, "{name}");
        assert_eq!(content.y, layout.window_margin_block, "{name}");
    }
    assert_eq!(PageProps::default().width, PageWidth::Readable);
}

/// WS-9 Phase D (requested by WS-10 Phase B): on Windows, a page's title
/// is a `Title1` heading above its content, at the block margin, one page
/// gap above the first child (macOS and GNOME title the window instead:
/// `a_page_title_titles_the_window_where_the_idiom_has_no_in_content_title`).
#[test]
fn a_page_title_is_a_title1_heading_above_its_content() {
    for (name, table) in TABLES {
        let layout = table();
        // A fixed preset, not the host's `Theme::system()`: the heading's
        // type style differs between platforms, and only Windows shows it.
        let ui = HeadlessUi::new(
            App::new()
                .window(
                    Window::new("t", || {
                        Page::new()
                            .title("Appearance")
                            .child(Text::new("first"))
                            .into()
                    })
                    .size(500.0, 400.0),
                )
                .theme(Theme::fluent().with_layout(layout)),
        );
        let title = alignment_rect(&ui, "Appearance");
        assert_eq!(
            (title.x, title.y),
            (layout.window_margin, layout.window_margin_block),
            "{name}"
        );
        let size = ui
            .widget(ui.find_by_text("Appearance").expect("title"))
            .font_size;
        assert_eq!(
            size,
            Some(
                Theme::fluent()
                    .type_scale
                    .resolve(TextRole::Title1, &DefaultMetrics.body_font())
                    .size
            ),
            "{name}"
        );
        let first = alignment_rect(&ui, "first");
        assert_eq!(first.y - (title.y + title.height), layout.control, "{name}");
    }
    let page = Page::new().title("A");
    assert_eq!(page.props.title.as_deref(), Some("A"));
    assert_eq!(PageProps::default().title, None);
}

/// WS-10B2 batch 4: a window has one title (`DESIGN_SYSTEM.md` §6.4). On
/// macOS and GNOME a page's title becomes the window's title and draws no
/// heading (nor the gap after one); Windows draws the large in-content
/// heading and leaves the window's title alone. An idiom switch moves it.
#[test]
fn a_page_title_titles_the_window_where_the_idiom_has_no_in_content_title() {
    let theme = crate::reactive::signal(Theme::macos());
    let mut ui = HeadlessUi::new(
        App::new()
            .window(
                Window::new("Settings", || {
                    Page::new()
                        .title("Appearance")
                        .child(Text::new("first"))
                        .into()
                })
                .size(500.0, 400.0),
            )
            .theme(theme),
    );
    let window_title = |ui: &HeadlessUi| ui.windows.values().next().expect("window").title.clone();
    let heading_shown = |ui: &HeadlessUi| {
        ui.find_by_text("Appearance")
            .is_some_and(|id| !ui.is_hidden(id))
    };
    for (name, next, in_content) in [
        ("macos", Theme::macos(), false),
        ("windows", Theme::fluent(), true),
        ("gnome", Theme::adwaita(), false),
    ] {
        theme.set(next.clone());
        ui.flush();
        assert_eq!(heading_shown(&ui), in_content, "{name}: the heading");
        let margin = next.layout.window_margin_block;
        let first = alignment_rect(&ui, "first");
        if in_content {
            assert!(first.y > margin, "{name}: below the heading");
        } else {
            assert_eq!(first.y, margin, "{name}: no heading, no gap");
            assert_eq!(
                window_title(&ui),
                "Appearance",
                "{name}: the window's title"
            );
        }
    }
}

#[test]
fn a_page_test_id_names_its_scroll_view_and_its_heading() {
    let ui = run(LayoutMetrics::macos(), 500.0, 400.0, || {
        Page::new()
            .title("Appearance")
            .test_id("settings")
            .child(Text::new("first"))
            .into()
    });
    let scroll = ui
        .find_by_test_id("settings")
        .expect("the page's scroll view");
    assert_eq!(ui.widget(scroll).kind, WidgetKind::Scroll);
    assert_eq!(
        ui.find_by_test_id("settings.title"),
        ui.find_by_text("Appearance")
    );
    // Without a test id, neither is named.
    let ui = run(LayoutMetrics::macos(), 500.0, 400.0, || {
        Page::new().title("Appearance").into()
    });
    assert_eq!(ui.find_by_test_id("settings.title"), None);
}

/// Acceptance: a `Page` scrolls when it is shorter than its content, and
/// a page that fits still fills its window (its content column is at least
/// the viewport's height).
#[test]
fn a_page_scrolls_when_shorter_than_its_content() {
    let ui = run(LayoutMetrics::macos(), 300.0, 200.0, || {
        Page::new()
            .children((0..30).map(|i| Text::new(format!("row {i}"))))
            .into()
    });
    let scroll = ui.widget(ui.only(WidgetKind::Scroll));
    assert_eq!((scroll.frame.width, scroll.frame.height), (300.0, 200.0));
    let (_, content_height) = scroll.scroll_content.expect("a content size");
    assert!(content_height > 200.0, "content {content_height}");
    let last = frame(&ui, "row 29");
    assert_eq!(last.y + last.height + 20.0, content_height, "margin below");

    let ui = run(LayoutMetrics::macos(), 300.0, 200.0, || {
        Page::new()
            .child(Text::new("top"))
            .child(crate::view::Spacer::new())
            .child(Text::new("bottom"))
            .into()
    });
    let bottom = frame(&ui, "bottom");
    assert_eq!(bottom.y + bottom.height, 200.0 - 20.0, "fills the viewport");
    // A page that lists its own Scroll does not scroll itself, and
    // `PageScroll::Never` turns it off.
    let ui = run(LayoutMetrics::macos(), 300.0, 200.0, || {
        Page::new()
            .scroll(PageScroll::Never)
            .children((0..30).map(|i| Text::new(format!("row {i}"))))
            .child(Text::new("last").test_id("never"))
            .into()
    });
    let last = ui.find_by_test_id("never").expect("the last row");
    assert_eq!(
        ui.widget(last).frame,
        ui.absolute_frame(last),
        "no scroll view"
    );
    assert!(ui.absolute_frame(last).y > 200.0, "overflows the window");
}

/// Metrics whose small controls are visibly different, so a size class
/// shows in the frames.
struct SizedMetrics;
impl PlatformMetrics for SizedMetrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        let m = DefaultMetrics.control_metrics(kind, size);
        match (kind, size) {
            (WidgetKind::Button, ControlSize::Small) => m.with_chrome(10.0, 2.0),
            (WidgetKind::Button, ControlSize::Large) => m.with_chrome(40.0, 16.0),
            (WidgetKind::TextInput, ControlSize::Small) => {
                m.with_default_size(Some(120.0), Some(19.0))
            }
            _ => m,
        }
    }
    fn body_font(&self) -> TextStyle {
        DefaultMetrics.body_font()
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
}

fn sized(view: fn() -> View) -> Native {
    Native::new(view, SizedMetrics)
}

/// One native widget as the core created it, under custom metrics.
struct NativeWidget {
    frame: Rect,
    control_size: ControlSize,
}

/// The widgets a core creates in its first batch, by text or test id. The
/// headless backend takes no metrics, so tests with their own metrics read
/// the mutations (no scroll views here: frames are window-relative).
struct Native(std::collections::HashMap<String, NativeWidget>);

impl Native {
    fn new(view: fn() -> View, metrics: impl PlatformMetrics + 'static) -> Native {
        Native::themed(view, metrics, None)
    }

    fn themed(
        view: impl Fn() -> View + 'static,
        metrics: impl PlatformMetrics + 'static,
        layout: Option<LayoutMetrics>,
    ) -> Native {
        use crate::protocol::{Mutation, Prop};
        let mut app = App::new().window(Window::new("t", view).size(400.0, 300.0));
        if let Some(layout) = layout {
            app = app.theme(Theme::system().with_layout(layout));
        }
        let core = crate::UiCore::new(app);
        core.set_metrics(metrics);
        let mut names = std::collections::HashMap::new();
        let mut widgets = std::collections::HashMap::new();
        let apply =
            |id, prop: &Prop, w: &mut NativeWidget, names: &mut std::collections::HashMap<_, _>| {
                match prop {
                    Prop::Text(t) if !t.is_empty() => {
                        names.insert(id, t.clone());
                    }
                    Prop::AccessibilityIdentifier(t) => {
                        names.insert(id, t.clone());
                    }
                    Prop::ControlSize(size) => w.control_size = *size,
                    _ => {}
                }
            };
        for m in core.init() {
            match m {
                Mutation::Create { id, props, .. } => {
                    let mut w = NativeWidget {
                        frame: Rect::default(),
                        control_size: ControlSize::Regular,
                    };
                    for p in &props {
                        apply(id, p, &mut w, &mut names);
                    }
                    widgets.insert(id, w);
                }
                Mutation::SetProp { id, prop } => {
                    if let Some(w) = widgets.get_mut(&id) {
                        apply(id, &prop, w, &mut names);
                    }
                }
                Mutation::SetFrame { id, frame } => {
                    if let Some(w) = widgets.get_mut(&id) {
                        w.frame = frame;
                    }
                }
                _ => {}
            }
        }
        Native(
            widgets
                .into_iter()
                .filter_map(|(id, w)| Some((names.get(&id)?.clone(), w)))
                .collect(),
        )
    }

    fn get(&self, name: &str) -> &NativeWidget {
        self.0.get(name).unwrap_or_else(|| panic!("no {name:?}"))
    }
}

/// Acceptance: a control inside a small-size scope is measured at
/// `ControlSize::Small` and told to draw at it; its own size and a nearer
/// scope win; content built later (a `Dyn`) inherits too.
#[test]
fn a_control_inside_a_small_scope_is_measured_small() {
    let ui = sized(|| {
        Column::new()
            .align(Align::Start)
            .child(Button::new("Save").test_id("regular"))
            .child(ControlSizeScope::new(
                ControlSize::Small,
                Column::new()
                    .align(Align::Start)
                    .child(Button::new("Save").test_id("small"))
                    .child(TextInput::new().test_id("field"))
                    .child(
                        Button::new("Save")
                            .test_id("large")
                            .control_size(ControlSize::Large),
                    )
                    .child(ControlSizeScope::new(
                        ControlSize::Regular,
                        Button::new("Save").test_id("nearer"),
                    ))
                    .child(crate::view::Dyn::new(|| {
                        Button::new("Save").test_id("later").into()
                    })),
            ))
            .into()
    });
    let w = |t: &str| ui.get(t);
    let regular = w("regular").frame;
    let small = w("small").frame;
    // Same text, small chrome: 10 × 2 instead of 24 × 8.
    assert_eq!(small.width, regular.width - 14.0);
    assert_eq!(small.height, regular.height - 6.0);
    assert_eq!(w("small").control_size, ControlSize::Small);
    let field = ui.get("field");
    assert_eq!((field.frame.width, field.frame.height), (120.0, 19.0));
    assert_eq!(field.control_size, ControlSize::Small);
    assert_eq!(w("large").control_size, ControlSize::Large);
    assert_eq!(w("large").frame.height, regular.height + 8.0);
    assert_eq!(w("nearer").control_size, ControlSize::Regular);
    assert_eq!(
        w("nearer").frame,
        Rect {
            y: w("nearer").frame.y,
            ..regular
        }
    );
    assert_eq!(w("later").control_size, ControlSize::Small);
    assert_eq!(w("later").frame.height, small.height);
}

/// The primitives take a control size as a prop, and components built
/// inside can read it.
#[test]
fn primitives_carry_a_control_size_and_components_can_read_it() {
    let ui = sized(|| {
        VStack::new()
            .control_size(ControlSize::Small)
            .align(Align::Start)
            .child(Button::new("in"))
            .child(crate::view::Dyn::new(|| {
                Text::new(format!("{:?}", use_control_size())).into()
            }))
            .into()
    });
    assert_eq!(ui.get("in").control_size, ControlSize::Small);
    ui.get("Small");
    assert_eq!(StackProps::vertical().control_size, None);
    let _ = ContentPlacement::default();
}

/// A settled tree costs one semantic walk and no extra layout: resizing a
/// window whose rows keep their heights moves no margin, and an identical
/// rebuild emits no frame.
#[test]
fn a_settled_tree_takes_no_extra_layout_round() {
    use crate::layout::SEMANTIC_ROUNDS_RUN;
    use crate::reactive::signal;
    let rounds = || SEMANTIC_ROUNDS_RUN.with(|n| n.get());
    let again = signal(0u32);
    let start = rounds();
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        VStack::new()
            .child(Button::new("again").on_click(move || again.update(|n| *n += 1)))
            .child(crate::view::Dyn::new(move || {
                again.get();
                VStack::new()
                    .children((0..20).map(|i| {
                        HStack::new()
                            .child(Text::new(format!("label {i}")))
                            .child(Button::new(format!("button {i}")).font_size(17.0))
                    }))
                    .into()
            }))
            .into()
    })));
    // The rows need baseline margins (the 17pt button's text sits lower
    // than the label's), and even the first layout places them without a
    // second round: they are predicted before it.
    assert_ne!(
        frame(&ui, "label 3").y,
        frame(&ui, "button 3").y,
        "the rows align baselines, not tops"
    );
    assert_eq!(rounds(), start, "the first layout needed no second round");
    let settled = rounds();
    ui.resize(crate::WindowId(1), 700.0, 500.0);
    assert_eq!(rounds(), settled, "a resize that keeps row heights");
    let before = frame(&ui, "label 3");
    ui.click("again");
    assert_eq!(frame(&ui, "label 3"), before);
}

/// A divider in a baseline row still spans the row's height from its top,
/// and a spacer takes no part: neither has a line of text to align.
#[test]
fn dividers_and_spacers_stay_out_of_baseline_alignment() {
    let ui = run(LayoutMetrics::macos(), 400.0, 300.0, || {
        HStack::new()
            .child(Text::new("big").font_size(30.0))
            .child(crate::view::Divider::new())
            .child(crate::view::Spacer::new())
            .child(Button::new("b"))
            .into()
    });
    let row_height = frame(&ui, "big")
        .height
        .max(frame(&ui, "b").y + frame(&ui, "b").height);
    let divider = ui.widget(ui.only(WidgetKind::Divider)).frame;
    assert_eq!(divider.y, 0.0);
    assert_eq!(divider.height, row_height);
    assert_baselines_meet(&ui, &[("big", 30.0), ("b", 13.0)], PIXEL);
}

// ---------------------------------------------------------------------
// WS-9 Phase B review (Astra): regressions.
// ---------------------------------------------------------------------

/// Review finding 1: a page's structure does not depend on its children.
/// Adding a list (a growing `Scroll`) to a page while a field in it is
/// being edited keeps the field: same widget, still focused, text kept.
/// (A field without a binding is remounted by any rebuild once typed in,
/// page or not: the reconciler's rule, so the probe binds it.)
#[test]
fn adding_a_list_to_a_page_keeps_the_field_being_edited() {
    use crate::reactive::signal;
    let list = signal(false);
    let name = signal(String::new());
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        crate::view::Dyn::new(move || {
            let mut page = Page::new()
                .child(Text::new("Name"))
                .child(TextInput::new().bind(name).test_id("field"));
            if list.get() {
                page = page.child(Scroll::new(Column::new().child(Text::new("item"))).grow());
            }
            page.into()
        })
        .into()
    })));
    let field = ui.find_by_test_id("field").expect("the field");
    let root = ui.native_children(crate::protocol::NativeParent::Window(crate::WindowId(1)));
    ui.focus(field);
    ui.type_text(field, "draft");
    list.set(true);
    ui.flush();
    assert!(ui.has_text("item"), "the list is shown");
    assert_eq!(ui.find_by_test_id("field"), Some(field), "not remounted");
    assert_eq!(ui.focused(), Some(field));
    assert_eq!(ui.widget(field).text, "draft");
    assert_eq!(
        ui.native_children(crate::protocol::NativeParent::Window(crate::WindowId(1))),
        root,
        "the page's root view is the same"
    );
    list.set(false);
    ui.flush();
    assert_eq!(ui.find_by_test_id("field"), Some(field));
    assert_eq!(ui.widget(field).text, "draft");
}

/// Review finding 1: a page with a list and more other content than fits
/// scrolls, so everything stays reachable, and the list keeps at least
/// three rows' height (the theme's list floor).
#[test]
fn a_page_with_a_list_and_too_much_else_keeps_everything_reachable() {
    for (name, table) in TABLES {
        let layout = table();
        let ui = run(layout, 300.0, 200.0, || {
            Page::new()
                .child(
                    Scroll::new(
                        Column::new().children((0..50).map(|i| Text::new(format!("item {i}")))),
                    )
                    .grow()
                    .test_id("list"),
                )
                .children((0..20).map(|i| Text::new(format!("row {i}"))))
                .child(Button::new("footer"))
                .into()
        });
        let windows = ui.native_children(crate::protocol::NativeParent::Window(crate::WindowId(1)));
        let [outer] = windows[..] else {
            panic!("{name}: one root view, got {windows:?}")
        };
        let outer = ui.widget(outer);
        assert_eq!(outer.kind, WidgetKind::Scroll, "{name}");
        let (_, content_height) = outer.scroll_content.expect("a content size");
        let footer = ui.widget(ui.find_by_text("footer").unwrap()).frame;
        assert!(
            footer.y + footer.height <= content_height,
            "{name}: the footer is inside the page's scrolling content"
        );
        assert!(content_height > 200.0, "{name}: the page scrolls");
        let list = ui.widget(ui.find_by_test_id("list").unwrap()).frame;
        assert!(
            list.height >= layout.row_height_regular * 3.0,
            "{name}: the list keeps three rows: {}",
            list.height
        );
    }
}

/// Review finding 2: switching a row from start to baseline alignment
/// takes effect without a resize (the Taffy style is the same either way,
/// so the store has to compare the semantics).
#[test]
fn entering_baseline_alignment_moves_children_at_once() {
    use crate::reactive::signal;
    let baseline = signal(false);
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        crate::view::Dyn::new(move || {
            let align = if baseline.get() {
                Align::Baseline
            } else {
                Align::Start
            };
            Row::new()
                .align(align)
                .child(Text::new("big").font_size(36.0))
                .child(Text::new("small"))
                .into()
        })
        .into()
    })));
    assert_eq!(frame(&ui, "small").y, 0.0);
    baseline.set(true);
    ui.flush();
    assert!(frame(&ui, "small").y > 0.0, "moved down to the baseline");
    assert_baselines_meet(&ui, &[("big", 36.0), ("small", 13.0)], PIXEL);
}

/// Review finding 3: a text field drawn taller than its natural height
/// keeps its text near the top until it has 8pt to spare, then centres
/// what is left, as the AppKit cell does; a label next to it meets it.
#[test]
fn a_tall_field_shares_a_baseline_with_its_label() {
    for height in [22.0, 32.0, 64.0] {
        let ui = run(LayoutMetrics::macos(), 600.0, 300.0, move || {
            HStack::new()
                .child(Text::new("Name"))
                .child(TextInput::new().height(height).test_id("field"))
                .into()
        });
        let label = first_baseline(&ui, "Name", 13.0);
        let field = baseline_by_test_id(&ui, "field", 13.0);
        assert!(
            (label - field).abs() <= PIXEL,
            "{height}: {label} vs {field}"
        );
    }
}

/// Faithful copies of the Win32 backend's metric constructors at 96 DPI
/// with Segoe UI 9pt (`aluminium-windows/src/win32/metrics.rs`): no text
/// insets, one size class.
#[derive(Clone)]
struct Win32Like;
impl PlatformMetrics for Win32Like {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        let base = DefaultMetrics.control_metrics(kind, size);
        let (body, edit_height) = (12.0, 23.0);
        match kind {
            WidgetKind::Label => ControlMetrics::chrome(2.0, 0.0),
            // BCM_GETIDEALSIZE minus the text: 23px tall with a 16px line.
            WidgetKind::Button => ControlMetrics::chrome(16.0, 7.0),
            WidgetKind::Checkbox | WidgetKind::RadioGroup => ControlMetrics::chrome(20.0, 1.0),
            WidgetKind::Select => ControlMetrics::chrome(30.0, 8.0),
            WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::NumberInput => {
                ControlMetrics::fixed(base.default_width.unwrap_or(180.0), edit_height)
                    .with_chrome(base.chrome.width, edit_height - body)
                    .with_height_per_font_point(base.height_per_font_point)
            }
            _ => base,
        }
    }
    fn body_font(&self) -> TextStyle {
        TextStyle {
            size: 12.0,
            ..TextStyle::default()
        }
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
}

/// Faithful copies of what the GTK backend measures under Adwaita
/// (`aluminium-gtk/src/linux/metrics.rs`): 34px buttons and entries, no
/// text insets.
#[derive(Clone)]
struct GtkLike;
impl PlatformMetrics for GtkLike {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        let base = DefaultMetrics.control_metrics(kind, size);
        let line = 13.0 * 1.2;
        match kind {
            WidgetKind::Label => ControlMetrics::chrome(4.0, 0.0),
            WidgetKind::Button | WidgetKind::Select => {
                ControlMetrics::chrome(34.0, 34.0 - line).with_default_size(None, Some(34.0))
            }
            WidgetKind::Checkbox | WidgetKind::RadioGroup => ControlMetrics::chrome(28.0, 4.0),
            WidgetKind::TextInput | WidgetKind::SecureInput | WidgetKind::NumberInput => {
                ControlMetrics::fixed(180.0, 34.0).with_chrome(base.chrome.width, 34.0 - 13.0)
            }
            _ => base,
        }
    }
    fn body_font(&self) -> TextStyle {
        DefaultMetrics.body_font()
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
}

/// Review finding 4: under each platform's own metrics and layout table, a
/// label, a field, a 64pt button and a checkbox in an `HStack` share a
/// first baseline. Win32 and GTK report no text inset, so their controls
/// are taken to centre their first line: the label is not aligned to the
/// tall button's bottom edge.
#[test]
fn baselines_meet_under_each_platforms_metrics() {
    fn view() -> View {
        HStack::new()
            .child(Text::new("Name"))
            .child(TextInput::new().test_id("field"))
            .child(Button::new("Tall").height(64.0))
            .child(Checkbox::new("Check"))
            .into()
    }
    fn check(name: &str, metrics: impl PlatformMetrics + Clone + 'static, layout: LayoutMetrics) {
        let ui = Native::themed(view, metrics.clone(), Some(layout));
        let style = metrics.body_font();
        let font = HeuristicMeasurer.font_metrics(&style);
        let line = HeuristicMeasurer.measure("", &style, None).height;
        // Computed here, not by the layout pass: each control's first line
        // is where its metrics put it, or centred without a text inset.
        let baseline = |name: &str, kind: WidgetKind| {
            let f = ui.get(name).frame;
            let m = metrics.control_metrics(kind, ControlSize::Regular);
            let natural = m
                .default_height_for(style.size, style.size)
                .unwrap_or(line + m.chrome.height);
            f.y + m
                .first_baseline_in(f.height, natural, &font)
                .unwrap_or((f.height - line) / 2.0 + font.ascent)
        };
        let label = baseline("Name", WidgetKind::Label);
        for (other, kind) in [
            ("field", WidgetKind::TextInput),
            ("Tall", WidgetKind::Button),
            ("Check", WidgetKind::Checkbox),
        ] {
            let b = baseline(other, kind);
            assert!(
                (label - b).abs() <= PIXEL,
                "{name}: Name {label} vs {other} {b}"
            );
        }
        let tall = ui.get("Tall").frame;
        assert!(
            label < tall.y + tall.height - line,
            "{name}: the label is not at the button's bottom"
        );
    }
    check("macos", DefaultMetrics, LayoutMetrics::macos());
    check("windows", Win32Like, LayoutMetrics::windows());
    check("gnome", GtkLike, LayoutMetrics::gnome());
}

/// Review finding 5: baselines propagate through any nesting depth on the
/// first layout. Six nested rows, each with a bigger label than the one
/// inside: the first frames are the settled ones (a resize that changes no
/// height moves nothing).
#[test]
fn deeply_nested_rows_are_settled_on_first_mount() {
    fn nest(depth: u32) -> View {
        let label = Text::new(format!("depth {depth}")).font_size(10.0 + depth as f32 * 4.0);
        if depth == 0 {
            return HStack::new().child(label).child(Button::new("leaf")).into();
        }
        HStack::new().child(nest(depth - 1)).child(label).into()
    }
    let mut ui = run(LayoutMetrics::macos(), 900.0, 300.0, || nest(6));
    let names: Vec<String> = (0..=6)
        .map(|d| format!("depth {d}"))
        .chain(["leaf".to_string()])
        .collect();
    let first: Vec<Rect> = names.iter().map(|n| window_frame(&ui, n)).collect();
    ui.resize(crate::WindowId(1), 901.0, 300.0);
    let again: Vec<Rect> = names.iter().map(|n| window_frame(&ui, n)).collect();
    assert_eq!(first, again);
    let texts: Vec<(&str, f32)> = names
        .iter()
        .enumerate()
        .map(|(d, n)| {
            (
                n.as_str(),
                if d == 7 { 13.0 } else { 10.0 + d as f32 * 4.0 },
            )
        })
        .collect();
    assert_baselines_meet(&ui, &texts, PIXEL);
}

/// Review minor: a span past the grid's track limit is clamped, not a
/// panic in Taffy's line arithmetic.
#[test]
fn a_huge_grid_span_is_clamped() {
    let ui = run(LayoutMetrics::macos(), 400.0, 300.0, || {
        Grid::new()
            .row([
                GridItem::new(Text::new("wide")).span(u16::MAX),
                GridItem::new(Text::new("next")),
            ])
            .row([GridItem::new(Text::new("below")).span(32767)])
            .into()
    });
    assert!(ui.has_text("next") && ui.has_text("below"));
}

/// Review minor: inside `ControlSizeScope::new_with`, a component reads the
/// scope's size while it is being built.
#[test]
fn a_component_built_inside_a_scope_reads_its_size() {
    let ui = sized(|| {
        ControlSizeScope::new_with(ControlSize::Small, || {
            let size = use_control_size();
            Column::new()
                .align(Align::Start)
                .child(Text::new(format!("{size:?}")))
                .child(Button::new("in"))
        })
        .into()
    });
    ui.get("Small");
    assert_eq!(ui.get("in").control_size, ControlSize::Small);
}

/// A control with no text (a slider) in a baseline row is centred on the
/// row's line of text, not aligned by its bottom edge (which put a label
/// 9pt below its slider's middle in the colour mixer). A row with no text
/// still aligns bottom edges.
#[test]
fn a_control_without_text_is_centred_on_the_rows_text() {
    let ui = run(LayoutMetrics::macos(), 500.0, 300.0, || {
        Column::new()
            .child(
                HStack::new()
                    .child(Text::new("R"))
                    .child(crate::view::Slider::new(0.0, 1.0).grow().test_id("slider"))
                    .child(Text::new("big").font_size(30.0)),
            )
            .into()
    });
    let font = HeuristicMeasurer.font_metrics(&TextStyle::default());
    let glyph_middle = first_baseline(&ui, "R", 13.0) - (font.ascent - font.descent) / 2.0;
    let slider = ui.absolute_frame(ui.find_by_test_id("slider").unwrap());
    let middle = slider.y + slider.height / 2.0;
    assert!(
        (middle - glyph_middle).abs() <= PIXEL,
        "{middle} vs {glyph_middle}"
    );
    assert_baselines_meet(&ui, &[("R", 13.0), ("big", 30.0)], PIXEL);
}

// ---------------------------------------------------------------------
// WS-9 Phase B review round 2 (Astra): regressions.
// ---------------------------------------------------------------------

/// Round 2, finding 1: a list wrapped in a scope (here an empty
/// `ThemeScope::modify`) still keeps the three-row floor in a page that
/// has to scroll.
#[test]
fn a_scoped_list_in_a_page_keeps_three_rows() {
    let layout = LayoutMetrics::macos();
    let ui = run(layout, 300.0, 200.0, || {
        Page::new()
            .child(ThemeScope::modify(
                |_| {},
                Scroll::new(
                    Column::new().children((0..35).map(|i| Text::new(format!("item {i}")))),
                )
                .grow()
                .test_id("list"),
            ))
            .children((0..20).map(|i| Text::new(format!("row {i}"))))
            .child(Button::new("footer"))
            .into()
    });
    let list = ui.widget(ui.find_by_test_id("list").unwrap()).frame;
    assert!(
        list.height >= layout.row_height_regular * 3.0,
        "the scoped list keeps three rows: {}",
        list.height
    );
}

fn keyed_buttons(edit: fn(Button) -> Button) -> View {
    crate::view::list_keyed_with(
        || vec![1u32, 2],
        |i| *i,
        move |i| edit(Button::new(format!("b{}", i.get()))).into(),
    )
}

/// Round 2, finding 2: the semantic pass keeps WS-3A2's transfer of a
/// keyed row's outer layout to its transparent host: two 30pt buttons with
/// 10pt margins in a 400pt raw column are 380pt wide at y = 10 and 60.
#[test]
fn keyed_rows_keep_their_margins_through_the_semantic_pass() {
    let ui = HeadlessUi::new(
        App::new().window(
            Window::new("t", || {
                Column::new()
                    .child(keyed_buttons(|b| b.height(30.0).margin(10.0)))
                    .into()
            })
            .size(400.0, 300.0),
        ),
    );
    let (b1, b2) = (window_frame(&ui, "b1"), window_frame(&ui, "b2"));
    assert_eq!((b1.x, b1.y, b1.width), (10.0, 10.0, 380.0));
    assert_eq!((b2.x, b2.y, b2.width), (10.0, 60.0, 380.0));
}

/// Round 2, finding 3: a control-size scope around a keyed list keeps its
/// rows layout-transparent (`rows_are_boundaries` is forwarded), so at
/// `Regular` nothing moves.
#[test]
fn a_control_size_scope_keeps_keyed_rows_transparent() {
    fn rows() -> View {
        keyed_buttons(|b| b.height_percent(50.0))
    }
    let plain = run(LayoutMetrics::macos(), 400.0, 300.0, || {
        Column::new().height(108.0).child(rows()).into()
    });
    let scoped = run(LayoutMetrics::macos(), 400.0, 300.0, || {
        Column::new()
            .height(108.0)
            .child(ControlSizeScope::new(ControlSize::Regular, rows()))
            .into()
    });
    for name in ["b1", "b2"] {
        assert_eq!(
            window_frame(&scoped, name),
            window_frame(&plain, name),
            "{name}"
        );
    }
}

/// Round 2, finding 4: without a text inset a radio group's first line is
/// its first row, not the middle of the group: a label beside it stays put
/// whether it has one option or three.
#[test]
fn a_label_stays_with_a_radio_groups_first_option() {
    fn one() -> View {
        HStack::new()
            .child(Text::new("Size"))
            .child(crate::view::RadioGroup::new(["Small"]).test_id("radio"))
            .into()
    }
    fn three() -> View {
        HStack::new()
            .child(Text::new("Size"))
            .child(crate::view::RadioGroup::new(["Small", "Medium", "Large"]).test_id("radio"))
            .into()
    }
    for (name, a, b) in [
        (
            "win32",
            Native::themed(one, Win32Like, Some(LayoutMetrics::windows())),
            Native::themed(three, Win32Like, Some(LayoutMetrics::windows())),
        ),
        (
            "gtk",
            Native::themed(one, GtkLike, Some(LayoutMetrics::gnome())),
            Native::themed(three, GtkLike, Some(LayoutMetrics::gnome())),
        ),
    ] {
        assert_eq!(
            a.get("Size").frame.y,
            b.get("Size").frame.y,
            "{name}: the label stays with option 1"
        );
        assert_eq!(b.get("radio").frame.y, a.get("radio").frame.y, "{name}");
    }
}

/// Round 2, finding 5: a nested row whose first child is a slider reports
/// its text's baseline (the slider is centred on that text), so a label
/// outside meets the label inside.
#[test]
fn a_nested_row_led_by_a_slider_aligns_by_its_text() {
    let ui = run(LayoutMetrics::macos(), 600.0, 300.0, || {
        HStack::new()
            .child(Text::new("outer"))
            .child(
                HStack::new()
                    .child(crate::view::Slider::new(0.0, 1.0).height(40.0))
                    .child(Text::new("inner")),
            )
            .into()
    });
    assert_baselines_meet(&ui, &[("outer", 13.0), ("inner", 13.0)], PIXEL);
}

/// WS-9 Phase D acceptance: a two-column grid narrower than its columns'
/// minimums stacks its cells in row-major order; widening it restores the
/// two columns, with no `Create` or `Destroy` either way. The decision is
/// the grid's own width: in the same window, beside a sidebar, it stacks.
#[test]
fn a_collapsing_grid_stacks_when_narrow_and_restores_its_columns() {
    use crate::protocol::{Event, Mutation, Prop, WidgetId};
    use crate::view::TextInput;
    use crate::{UiCore, WindowId};
    use std::collections::HashMap;

    struct Probe {
        core: UiCore,
        ids: HashMap<String, WidgetId>,
        frames: HashMap<WidgetId, Rect>,
    }
    impl Probe {
        fn new(sidebar: f32, width: f32) -> Self {
            let core = UiCore::new(
                App::new().window(
                    Window::new("t", move || {
                        HStack::new()
                            .child(Column::new().width(sidebar))
                            .child(
                                Column::new().grow().min_width(0.0).child(
                                    Grid::new()
                                        .collapse(GridCollapse::Stack)
                                        .row([
                                            GridItem::new(Text::new("Display name:")),
                                            GridItem::new(TextInput::new().width(220.0)),
                                        ])
                                        .row([
                                            GridItem::new(Text::new("Email:")),
                                            GridItem::new(TextInput::new().width(220.0)),
                                        ]),
                                ),
                            )
                            .into()
                    })
                    .size(width, 300.0),
                ),
            );
            core.set_measurer(crate::protocol::HeuristicMeasurer);
            let init = core.init();
            let mut probe = Self {
                core,
                ids: HashMap::new(),
                frames: HashMap::new(),
            };
            for m in &init {
                if let Mutation::Create { id, props, .. } = m {
                    for p in props {
                        if let Prop::Text(t) = p {
                            probe.ids.insert(t.clone(), *id);
                        }
                    }
                }
            }
            probe.apply(&init);
            probe
        }
        fn apply(&mut self, batch: &[Mutation]) {
            assert!(
                !batch.iter().any(|m| matches!(m, Mutation::Destroy { .. })),
                "{batch:?}"
            );
            for m in batch {
                if let Mutation::SetFrame { id, frame } = m {
                    self.frames.insert(*id, *frame);
                }
            }
        }
        fn resize(&mut self, width: f32) {
            let batch = self.core.handle_event(Event::WindowResized {
                window: WindowId(1),
                width,
                height: 300.0,
            });
            assert!(
                !batch.iter().any(|m| matches!(m, Mutation::Create { .. })),
                "{batch:?}"
            );
            self.apply(&batch);
        }
        fn frame(&self, text: &str) -> Rect {
            self.frames[&self.ids[text]]
        }
        fn stacked(&self) -> bool {
            let (name, email) = (self.frame("Display name:"), self.frame("Email:"));
            (name.x - email.x).abs() < 4.0 && email.y > name.y + name.height + 20.0
        }
    }

    let mut grid = Probe::new(0.0, 600.0);
    assert!(!grid.stacked(), "wide: two columns");
    let wide = (grid.frame("Display name:"), grid.frame("Email:"));
    // Narrower than the label column plus the 220pt fields.
    grid.resize(250.0);
    assert!(
        grid.stacked(),
        "narrow: one column, a field between the labels"
    );
    grid.resize(600.0);
    assert_eq!((grid.frame("Display name:"), grid.frame("Email:")), wide);
    // The grid's width, not the window's: a 400pt sidebar leaves it too
    // little of the same 600pt window.
    assert!(Probe::new(400.0, 600.0).stacked());
}

/// Astra, #45 round 1: a collapsed grid keeps a backdrop behind the cells
/// it lay behind. A one-row form section (a `span(2).behind()` surface,
/// then a label and a field) stacks the label over the field with the
/// surface behind both, rather than in a stacked row of its own.
#[test]
fn a_collapsed_grid_keeps_a_one_row_backdrop_behind_its_cells() {
    use crate::view::{Surface, TextInput};
    for width in [150.0, 600.0] {
        let ui = run(LayoutMetrics::macos(), width, 300.0, || {
            Grid::new()
                .collapse(GridCollapse::Stack)
                .row([
                    GridItem::new(Surface::new().test_id("backdrop"))
                        .span(2)
                        .behind(),
                    GridItem::new(Text::new("Display name:")),
                    GridItem::new(TextInput::new().width(220.0).test_id("field")),
                ])
                .into()
        });
        let label = frame(&ui, "Display name:");
        let field = ui.widget(ui.find_by_test_id("field").expect("field")).frame;
        let backdrop = ui
            .widget(ui.find_by_test_id("backdrop").expect("backdrop"))
            .frame;
        if width < 200.0 {
            assert!(
                field.y >= label.y + label.height,
                "stacked: {label:?} {field:?}"
            );
        }
        let bottom = (label.y + label.height).max(field.y + field.height);
        assert!(
            backdrop.y <= label.y.min(field.y) && backdrop.y + backdrop.height >= bottom,
            "{width}: the backdrop is behind both cells: {backdrop:?}, {label:?}, {field:?}"
        );
        assert_eq!(
            backdrop.width, width,
            "{width}: it spans the grid: {backdrop:?}"
        );
    }
}

/// A backdrop has no baseline to share: a card in front of it stays at the
/// top of the cell (a text-less surface's baseline is its bottom edge, so
/// it used to push the card down to its foot), and a press on the card
/// reaches the card, not the backdrop behind it.
#[test]
fn a_backdrop_does_not_move_or_cover_the_card_in_front_of_it() {
    use crate::view::Surface;
    let ui = run(LayoutMetrics::macos(), 420.0, 300.0, || {
        Grid::new()
            .row([
                GridItem::new(Surface::new().width(200.0).height(80.0).test_id("section")).behind(),
                GridItem::new(
                    Surface::new()
                        .width(120.0)
                        .height(40.0)
                        .on_click(|| {})
                        .test_id("card"),
                ),
            ])
            .into()
    });
    let section_id = ui.find_by_test_id("section").expect("section");
    let card_id = ui.find_by_test_id("card").expect("card");
    let section = ui.absolute_frame(section_id);
    let card = ui.absolute_frame(card_id);
    assert_eq!(card.y, section.y, "{card:?} over {section:?}");
    let (x, y) = (card.x + card.width / 2.0, card.y + card.height / 2.0);
    assert_eq!(ui.hit_test(crate::WindowId(1), x, y), Some(card_id));
}

/// Only a cell marked `behind()` is a backdrop when a grid stacks: a
/// control spanning two rows is a cell like any other and takes a stacked
/// row of its own, never another control's frame.
#[test]
fn a_collapsed_grid_stacks_a_row_spanning_control_on_its_own_row() {
    for width in [320.0, 120.0] {
        let ui = run(LayoutMetrics::macos(), width, 400.0, || {
            Grid::new()
                .collapse(GridCollapse::Stack)
                .columns([GridColumn::fit(), GridColumn::fit()])
                .row([
                    GridItem::new(Button::new("Open")),
                    GridItem::new(Button::new("Edit")).row_span(2),
                ])
                .row([GridItem::new(Button::new("Delete"))])
                .into()
        });
        let frames = ["Open", "Edit", "Delete"].map(|t| frame(&ui, t));
        for (i, a) in frames.iter().enumerate() {
            for b in &frames[i + 1..] {
                let apart = a.x + a.width <= b.x
                    || b.x + b.width <= a.x
                    || a.y + a.height <= b.y
                    || b.y + b.height <= a.y;
                assert!(apart, "{width}: {a:?} overlaps {b:?}");
            }
        }
        if width < 200.0 {
            let [open, edit, delete] = frames;
            assert!(open.y < edit.y && edit.y < delete.y, "{frames:?}");
        }
    }
}

/// A hidden cell takes no stacked row, so it leaves no extra gap.
#[test]
fn a_collapsed_grid_leaves_no_gap_for_a_hidden_cell() {
    let ui = run(LayoutMetrics::macos(), 120.0, 300.0, || {
        Grid::new()
            .collapse(GridCollapse::Stack)
            .row_spacing(10.0)
            .row([
                GridItem::new(Text::new("first label")),
                GridItem::new(Text::new("gone").hidden(true)),
            ])
            .row([
                GridItem::new(Text::new("second label")),
                GridItem::new(Text::new("third label")),
            ])
            .into()
    });
    let first = frame(&ui, "first label");
    let second = frame(&ui, "second label");
    let third = frame(&ui, "third label");
    assert!(third.y > second.y, "stacked: {second:?} {third:?}");
    assert_eq!(
        second.y - (first.y + first.height),
        10.0,
        "{first:?} {second:?}"
    );
}

/// The width a grid needs before it stacks counts a truncating label at
/// the width it can shrink to, as the layout does: a long file name that
/// truncates sits beside its tag in a narrow grid, and fits its column
/// rather than pushing the tag over.
#[test]
fn a_truncating_label_does_not_make_a_grid_collapse() {
    use crate::protocol::Truncation;
    let ui = run(LayoutMetrics::macos(), 190.0, 300.0, || {
        Grid::new()
            .collapse(GridCollapse::Stack)
            .columns([GridColumn::fill(), GridColumn::fit()])
            .row([
                GridItem::new(
                    Text::new("a-very-long-file-name-from-the-camera-0001.jpeg")
                        .truncation(Truncation::End),
                ),
                GridItem::new(Text::new("tag")),
            ])
            .into()
    });
    let name = frame(&ui, "a-very-long-file-name-from-the-camera-0001.jpeg");
    let tag = frame(&ui, "tag");
    assert_eq!(tag.y, name.y, "side by side: {name:?} {tag:?}");
    assert!(tag.x >= name.x + name.width, "{name:?} {tag:?}");
    assert!(
        tag.x + tag.width <= 190.0 + 2.0,
        "the tag is in the window: {tag:?}"
    );
    assert!(tag.width >= 20.0, "the tag keeps its width: {tag:?}");
}

/// A collapsing grid that keeps its columns gives each fill column at
/// least its cells' minimum, judged by the column's track rather than by
/// a cell's own width: a fixed-width cell can be wider than the track it
/// overflows. Two equal fill columns in 300 points hold cells 220 and 60
/// wide side by side, not the second over the first.
#[test]
fn a_collapsing_grid_gives_a_fixed_width_cell_its_track() {
    let ui = run(LayoutMetrics::macos(), 300.0, 200.0, || {
        Grid::new()
            .collapse(GridCollapse::Stack)
            .columns([GridColumn::fill(), GridColumn::fill()])
            .spacing(Length::Points(0.0))
            .row([
                GridItem::new(Text::new("wide").width(220.0)).justify(Align::Start),
                GridItem::new(Text::new("narrow").width(60.0)).justify(Align::Start),
            ])
            .into()
    });
    // Visible edges: a label's frame carries its alignment insets.
    let wide = alignment_rect(&ui, "wide");
    let narrow = alignment_rect(&ui, "narrow");
    assert_eq!(narrow.y, wide.y, "side by side: {wide:?} {narrow:?}");
    assert!(
        narrow.x >= wide.x + wide.width - 0.5,
        "the narrow cell starts after the wide one: {wide:?} {narrow:?}"
    );
    assert!(narrow.x + narrow.width <= 300.5, "{narrow:?}");
}

/// In the title bar, the window's title is the shown page's: of two pages
/// in tabs (both mounted), the current tab's titles it and follows the
/// selection; a page that goes, or whose title moves into the content,
/// gives the window back the title it had.
#[test]
fn only_the_shown_page_titles_the_window_and_a_page_gone_releases_it() {
    use crate::components::shell::{Tab, Tabs};
    let theme = crate::reactive::signal(Theme::macos());
    let tab = crate::reactive::signal(0u8);
    let present = crate::reactive::signal(true);
    let mut ui = HeadlessUi::new(
        App::new()
            .window(
                Window::new("App", move || {
                    crate::view::Dyn::new(move || {
                        if !present.get() {
                            return Text::new("no pages").into();
                        }
                        Tabs::new(tab)
                            .tab(Tab::new(0, "General", || {
                                Page::new()
                                    .title("General")
                                    .child(Text::new("general body"))
                            }))
                            .tab(Tab::new(1, "Advanced", || {
                                Page::new()
                                    .title("Advanced")
                                    .child(Text::new("advanced body"))
                            }))
                            .into()
                    })
                    .into()
                })
                .size(500.0, 400.0),
            )
            .theme(theme),
    );
    let window_title = |ui: &HeadlessUi| ui.windows.values().next().expect("window").title.clone();
    assert_eq!(window_title(&ui), "General", "the shown tab's page");
    tab.set(1);
    ui.flush();
    assert_eq!(window_title(&ui), "Advanced", "follows the tab");
    theme.set(Theme::fluent());
    ui.flush();
    assert_eq!(window_title(&ui), "App", "an in-content title releases it");
    theme.set(Theme::macos());
    ui.flush();
    assert_eq!(window_title(&ui), "Advanced");
    present.set(false);
    ui.flush();
    assert_eq!(window_title(&ui), "App", "the pages gone release it");
}

/// `gap` is the name everywhere; `spacing` is the same setter.
#[test]
fn gap_and_spacing_are_one_setter() {
    use crate::components::content::Group;
    use crate::components::layout::{Grid, HStack, Page, VStack};
    use crate::theme::Space;
    let points = 7.0;
    assert_eq!(
        VStack::new().gap(points).props,
        VStack::new().spacing(points).props
    );
    assert_eq!(
        HStack::new().gap(Space::Xs).props,
        HStack::new().spacing(Space::Xs).props
    );
    assert_eq!(
        Page::new().gap(points).props,
        Page::new().spacing(points).props
    );
    assert_eq!(
        Grid::new().gap(points).props,
        Grid::new().spacing(points).props
    );
    assert_eq!(
        Grid::new().row_gap(points).column_gap(Space::Xs).props,
        Grid::new()
            .row_spacing(points)
            .column_spacing(Space::Xs)
            .props
    );
    assert_eq!(
        Group::untitled().gap(points).props,
        Group::untitled().spacing(points).props
    );
    assert_ne!(VStack::new().gap(points).props, VStack::new().props);
    // The primitives too, and the last call wins.
    let gap = |mut view: Column| view.el_mut().style.gap;
    assert_eq!(gap(Column::new().spacing(points)), points);
    assert_eq!(gap(Column::new().spacing(points).gap(3.0)), 3.0);
    assert_eq!(gap(Column::new().gap(3.0).spacing(points)), points);
    assert_eq!(
        crate::view::Row::new().spacing(points).el_mut().style.gap,
        points
    );
    assert_eq!(Surface::new().spacing(points).el_mut().style.gap, points);
}

/// A row's first and last labels show their text at the stack's edges, as a
/// label directly in the stack does, and so does a label in a plain
/// wrapper: the edge that lines up is the visible one, however deep the
/// control is. Nothing between them moves.
#[test]
fn a_label_inside_a_row_or_a_wrapper_meets_the_stacks_edges() {
    for (name, table) in TABLES {
        let ui = run(table(), 400.0, 300.0, || {
            VStack::new()
                .child(Button::new("edge"))
                .child(
                    HStack::new()
                        .child(Text::new("first"))
                        .child(crate::view::Spacer::new())
                        .child(Text::new("last")),
                )
                .child(Column::new().child(Column::new().child(Text::new("wrapped"))))
                .child(
                    HStack::new()
                        .child(Button::new("lead"))
                        .child(crate::view::Spacer::new())
                        .child(Button::new("trail")),
                )
                .into()
        });
        let edge = alignment_rect(&ui, "edge");
        let right = |r: Rect| r.x + r.width;
        assert_eq!(alignment_rect(&ui, "first").x, edge.x, "{name}");
        assert_eq!(right(alignment_rect(&ui, "last")), right(edge), "{name}");
        assert_eq!(alignment_rect(&ui, "wrapped").x, edge.x, "{name}");
        // Controls whose frames are their visible edges stay put.
        assert_eq!(alignment_rect(&ui, "lead").x, edge.x, "{name}");
        assert_eq!(right(alignment_rect(&ui, "trail")), right(edge), "{name}");
    }
}

/// A row whose leading label is hidden lines up by what it shows instead,
/// and by the label again once that is back.
#[test]
fn a_rows_edge_follows_what_it_shows() {
    let shown = crate::reactive::signal(true);
    let mut ui = run(LayoutMetrics::macos(), 400.0, 300.0, move || {
        VStack::new()
            .child(
                HStack::new()
                    .child(Text::new("label").hidden(move || !shown.get()))
                    .child(Button::new("button")),
            )
            .into()
    });
    assert_eq!(alignment_rect(&ui, "label").x, 0.0);
    shown.set(false);
    ui.flush();
    assert_eq!(alignment_rect(&ui, "button").x, 0.0);
    shown.set(true);
    ui.flush();
    assert_eq!(alignment_rect(&ui, "label").x, 0.0);
}

/// Labels wrapped in a grid's cells line up with the fields and labels of
/// the same column, in columns and stacked.
#[test]
fn wrapped_labels_line_up_in_a_grid() {
    for width in [600.0, 120.0] {
        let ui = run(LayoutMetrics::macos(), width, 300.0, || {
            Grid::new()
                .collapse(GridCollapse::Stack)
                .row([
                    View::from(Column::new().child(Text::new("Name"))),
                    TextInput::new().min_width(100.0).test_id("field").into(),
                ])
                .row([
                    View::from(Text::new("Other")),
                    Column::new().child(Text::new("value")).into(),
                ])
                .into()
        });
        let field = ui.absolute_frame(ui.find_by_test_id("field").unwrap());
        assert_eq!(
            alignment_rect(&ui, "Name").x,
            alignment_rect(&ui, "Other").x,
            "{width}"
        );
        assert_eq!(alignment_rect(&ui, "value").x, field.x, "{width}");
    }
}

/// Lining up labels with the page's edges adds nothing to what the
/// page scrolls: its content is as wide as it is.
#[test]
fn labels_at_a_pages_edges_do_not_make_it_scroll_sideways() {
    for (name, table) in TABLES {
        let ui = run(table(), 400.0, 300.0, || {
            Page::new()
                .child(Column::new().grow())
                .child(
                    HStack::new()
                        .child(Text::new("first"))
                        .child(crate::view::Spacer::new())
                        .child(Text::new("last")),
                )
                .child(Column::new().child(Text::new("wrapped")))
                .into()
        });
        let scroll = ui.widget(ui.only(crate::protocol::WidgetKind::Scroll));
        assert_eq!(scroll.scroll_content.map(|c| c.0), Some(400.0), "{name}");
    }
}

/// Content wider than its scroll view counts in full, also the part a
/// centring column puts out on the left (over its padding there): only a
/// frame pushed out of its column for its text's sake does not.
#[test]
fn content_wider_than_its_scroll_view_counts_with_its_padding() {
    for (name, table) in TABLES {
        for (align, width) in [(Align::Start, 332.0), (Align::Center, 316.0)] {
            let ui = run(table(), 100.0, 300.0, move || {
                Scroll::new(
                    Column::new().padding(16.0).align(align).child(
                        Column::new()
                            .width(300.0)
                            .min_width(300.0)
                            .height(20.0)
                            .child(Text::new("wide")),
                    ),
                )
                .grow()
                .into()
            });
            let scroll = ui.widget(ui.only(crate::protocol::WidgetKind::Scroll));
            assert_eq!(
                scroll.scroll_content.map(|c| c.0),
                Some(width),
                "{name} {align:?}"
            );
        }
    }
}

/// An app's own negative margin is content drawn outside its place, not
/// the toolkit lining text up: the page's extent does not shrink by it.
#[test]
fn an_apps_negative_margin_is_not_taken_off_the_scroll_width() {
    for (name, table) in TABLES {
        let ui = run(table(), 100.0, 300.0, || {
            let mut wide = Column::new().width(300.0).min_width(300.0).height(20.0);
            wide.el_mut().style.margin.right = -25.0;
            Scroll::new(
                Column::new()
                    .padding(16.0)
                    .align(Align::Start)
                    .child(wide.child(Text::new("wide"))),
            )
            .grow()
            .into()
        });
        let scroll = ui.widget(ui.only(crate::protocol::WidgetKind::Scroll));
        assert_eq!(scroll.scroll_content.map(|c| c.0), Some(332.0), "{name}");
    }
}

/// Finding what is at a row's edges visits each nested row once, not once
/// for each edge (which doubled with every level).
#[test]
fn nested_rows_are_asked_for_their_edges_once_each() {
    fn nested(levels: usize) -> View {
        (0..levels).fold(Text::new("deep").into(), |inner: View, _| {
            crate::view::Row::new().child(inner).into()
        })
    }
    let visits = |levels: usize| {
        let before = crate::layout::EDGE_VISITS.with(|n| n.get());
        let ui = run(LayoutMetrics::macos(), 400.0, 300.0, move || {
            VStack::new().child(nested(levels)).into()
        });
        assert_eq!(
            ui.absolute_frame(ui.only(crate::protocol::WidgetKind::Label))
                .x,
            -2.0
        );
        crate::layout::EDGE_VISITS.with(|n| n.get()) - before
    };
    let (ten, twenty) = (visits(10), visits(20));
    assert!(
        twenty <= 2 * ten,
        "{ten} visits for 10 rows, {twenty} for 20"
    );
    assert!(twenty <= 21 * 4, "{twenty} visits for 20 rows");
}

// ---------------------------------------------------------------------------
// Hidden grids

/// `view` (a plain element), hidden while `hidden` says so.
fn hidden_while(view: impl Into<View>, hidden: crate::Signal<bool>) -> View {
    let mut view = view.into();
    let crate::view::ViewNode::Element(el) = &mut view.node else {
        panic!("not a plain element");
    };
    let get = std::rc::Rc::new(move || hidden.get());
    el.interaction.hidden = Some(crate::view::Reactive::Dynamic(get));
    view
}

/// Where [`hidden_grid`]'s grid is.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Place {
    /// Stretched across a column.
    Column,
    /// In a row, where its width comes from its own content.
    Row,
    /// In a cell of another collapsing grid.
    Cell,
}

const PLACES: [Place; 3] = [Place::Column, Place::Row, Place::Cell];

/// What [`hidden_grid`] shows, changed through its signals.
#[derive(Clone, Copy)]
struct HiddenGrid {
    hidden: crate::Signal<bool>,
    label: crate::Signal<&'static str>,
    gap: crate::Signal<f32>,
    rows: crate::Signal<usize>,
    place: Place,
}

/// "above", a form-like collapsing grid, then "below".
fn hidden_grid(s: HiddenGrid) -> View {
    let grid = move || {
        let mut grid = Grid::new()
            .collapse(GridCollapse::Stack)
            .row_spacing(s.gap.get());
        for i in 0..s.rows.get() {
            grid = grid.row([
                GridItem::new(Text::dynamic(move || format!("{} {i}", s.label.get()))),
                GridItem::new(TextInput::new().width(220.0).test_id(format!("field {i}"))),
            ]);
        }
        let grid = hidden_while(grid, s.hidden);
        match s.place {
            Place::Column => grid,
            Place::Row => Row::new().child(grid).into(),
            Place::Cell => Grid::new()
                .collapse(GridCollapse::Stack)
                .row([GridItem::new(Text::new("outer")), GridItem::new(grid)])
                .into(),
        }
    };
    Column::new()
        .child(Text::new("above"))
        .child(crate::view::Dyn::new(grid))
        .child(Text::new("below"))
        .into()
}

/// Every visible widget's text, test id and frame, in window order.
fn visible_frames(ui: &HeadlessUi) -> Vec<String> {
    let mut all: Vec<_> = ui.widgets.iter().collect();
    all.sort_by_key(|(_, w)| w.order);
    let mut lines: Vec<String> = all
        .into_iter()
        .filter(|(id, _)| !ui.is_hidden(**id))
        .map(|(id, w)| {
            let id = ui.absolute_frame(*id);
            format!("{:?} {:?} {id:?}", w.text, w.a11y_identifier)
        })
        .collect();
    lines.sort();
    lines
}

/// Run `steps` on a grid mounted at `width`, and compare what is shown
/// with the same grid mounted fresh in the state it ends in.
fn assert_as_fresh(
    what: &str,
    place: Place,
    width: f32,
    ends_at: f32,
    steps: impl Fn(&mut HeadlessUi, HiddenGrid),
) {
    let mount = |width: f32, init: Option<(bool, &'static str, f32, usize)>| {
        let made = std::rc::Rc::new(std::cell::Cell::new(None));
        let out = made.clone();
        let ui = run(LayoutMetrics::macos(), width, 400.0, move || {
            let (hidden, label, gap, rows) = init.unwrap_or((false, "Name", 8.0, 2));
            let s = HiddenGrid {
                hidden: crate::signal(hidden),
                label: crate::signal(label),
                gap: crate::signal(gap),
                rows: crate::signal(rows),
                place,
            };
            out.set(Some(s));
            hidden_grid(s)
        });
        (ui, made.get().expect("built"))
    };
    let (mut ui, s) = mount(width, None);
    steps(&mut ui, s);
    ui.flush();
    let end = (s.hidden.get(), s.label.get(), s.gap.get(), s.rows.get());
    let (fresh, _) = mount(ends_at, Some(end));
    assert_eq!(
        visible_frames(&ui),
        visible_frames(&fresh),
        "{what}, in a {place:?}, {width} to {ends_at}"
    );
}

const WIDE: f32 = 600.0;
const NARROW: f32 = 240.0;

/// A hidden collapsing grid takes no space and shows nothing, at a width
/// that keeps its columns and at one that stacks it.
#[test]
fn a_hidden_collapsing_grid_takes_no_space() {
    for place in PLACES {
        for width in [WIDE, NARROW] {
            assert_as_fresh("hidden", place, width, width, |ui, s| {
                s.hidden.set(true);
                ui.flush();
                assert!(ui
                    .widgets
                    .iter()
                    .filter(|(_, w)| w.a11y_identifier.is_some())
                    .all(|(id, _)| ui.is_hidden(*id)));
                if place != Place::Cell {
                    let (above, below) = (frame(ui, "above"), frame(ui, "below"));
                    assert_eq!(below.y, above.y + above.height, "{width}: no space");
                }
            });
        }
    }
}

/// Shown again, a hidden grid lays out as one never hidden: its columns
/// are not decided from the width 0 it has while hidden, and what changed
/// meanwhile counts.
#[test]
fn a_grid_shown_again_lays_out_as_if_never_hidden() {
    let hide = |ui: &mut HeadlessUi, s: HiddenGrid| {
        s.hidden.set(true);
        ui.flush();
    };
    for place in PLACES {
        for (from, to) in [
            (WIDE, WIDE),
            (NARROW, NARROW),
            (WIDE, NARROW),
            (NARROW, WIDE),
        ] {
            let resize = |ui: &mut HeadlessUi| {
                ui.resize(crate::WindowId(1), to, 400.0);
                ui.flush();
            };
            assert_as_fresh("shown again", place, from, to, |ui, s| {
                hide(ui, s);
                resize(ui);
                s.hidden.set(false);
            });
            assert_as_fresh("a new gap", place, from, to, |ui, s| {
                hide(ui, s);
                resize(ui);
                s.gap.set(20.0);
                ui.flush();
                s.hidden.set(false);
            });
            assert_as_fresh("a new row", place, from, to, |ui, s| {
                hide(ui, s);
                s.rows.set(3);
                ui.flush();
                resize(ui);
                s.hidden.set(false);
            });
            assert_as_fresh("a longer label", place, from, to, |ui, s| {
                hide(ui, s);
                resize(ui);
                s.label.set("A much longer label than before it was hidden");
                ui.flush();
                s.hidden.set(false);
            });
        }
    }
}
