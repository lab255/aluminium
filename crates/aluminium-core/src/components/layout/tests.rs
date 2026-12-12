//! The layout primitives under each starting layout table.

use super::*;
use crate::headless::HeadlessUi;
use crate::protocol::Rect;
use crate::style::{Align, Justify};
use crate::theme::{Insets, LayoutMetrics, Length, Space, Theme};
use crate::view::{Button, Column, Scroll, Text, View};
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
        assert_eq!(c.x - (b.x + b.width), layout.control, "{name}: HStack gap");
        // An HStack centres its children on the cross axis.
        assert_eq!(b.y + b.height / 2.0, c.y + c.height / 2.0, "{name}");
    }
}

#[test]
fn stack_props_are_plain_data() {
    let stack = VStack::new().spacing(Space::Group).align(Align::Center);
    assert_eq!(stack.props.spacing, Length::from(Space::Group));
    assert_eq!(stack.props.align, Some(Align::Center));
    assert_eq!(StackProps::vertical().align, None);
    assert_eq!(StackProps::horizontal().align, Some(Align::Center));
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
                .child(Scroll::new(Column::new()).grow())
                .child(Text::new("last"))
                .into()
        });
        let m = layout.window_margin;
        let first = frame(&ui, "first");
        assert_eq!((first.x, first.y), (m, m), "{name}");
        assert_eq!(first.width, 500.0 - 2.0 * m, "{name}");
        let last = frame(&ui, "last");
        assert_eq!(last.y + last.height, 400.0 - m, "{name}: at the bottom");
        let scroll = ui
            .widget(ui.only(crate::protocol::WidgetKind::Scroll))
            .frame;
        assert!(scroll.height > 0.0, "{name}: the scroll gets the room");
        assert_eq!(scroll.y - (first.y + first.height), layout.control);
    }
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
    let header = frame(&ui, "header");
    let inside = frame(&ui, "in");
    // The Windows margin and related gap, under the scope only.
    assert_eq!(inside.x, 24.0);
    assert_eq!(inside.y, header.y + header.height + 24.0);
    let next = frame(&ui, "next");
    assert_eq!(next.y - (inside.y + inside.height), 4.0);
    assert_eq!(
        PageProps::default().margin,
        Insets::all(Space::WindowMargin)
    );
}

/// First baselines from the Phase A API: a control's text inset plus its
/// font's ascent. An `HStack` centres its children, so a label at 13pt and
/// a button at 22pt sit at different heights and their baselines differ;
/// Phase B aligns them. This pins the arithmetic the alignment will use.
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
    // Label: centred, no inset. Its text box is its frame.
    let label = frame(&ui, "small");
    let font = measurer.font_metrics(&body);
    assert_eq!(small, label.y + font.ascent);
    // Button: 4pt inset above a 22pt line.
    let button = frame(&ui, "big");
    assert_eq!(large, button.y + 4.0 + 22.0 * 0.95);
    assert!(large > small, "unaligned until Phase B: {small} vs {large}");
    // The default font metrics add up to the measured line height.
    for style in [body, big] {
        let f = measurer.font_metrics(&style);
        let line = measurer.measure("", &style, None).height;
        assert!((f.ascent + f.descent + f.line_gap - line).abs() < 1e-4);
    }
}
