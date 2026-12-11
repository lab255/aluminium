//! End-to-end core tests: views → mutations → fake native tree → events.
//! These exercise exactly the protocol a real backend sees, with contract
//! validation on every batch.
//!
//! Layout: frames, stacks, spacing, scrolling, text measurement and default sizes.

mod common;
use common::*;

#[test]
fn every_widget_gets_a_frame() {
    let ui = app(|| {
        Column::new()
            .padding(10.0)
            .gap(5.0)
            .child(Text::new("a"))
            .child(Button::new("b"))
            .child(TextInput::new().placeholder("c"))
            .child(Checkbox::new("d"))
            .child(Slider::new(0.0, 10.0))
            .into()
    });
    assert_eq!(ui.widgets.len(), 5);
    for (id, w) in &ui.widgets {
        assert!(w.has_frame, "widget {id} has no frame");
        assert!(w.frame.width > 0.0, "widget {id} has zero width");
        assert!(w.frame.height > 0.0, "widget {id} has zero height");
    }
}

#[test]
fn column_stacks_vertically_with_gap_and_padding() {
    let ui = app(|| {
        Column::new()
            .padding(10.0)
            .gap(8.0)
            .align(Align::Start)
            .child(Text::new("first"))
            .child(Text::new("second"))
            .into()
    });
    let first = ui.widget(ui.find_by_text("first").unwrap());
    let second = ui.widget(ui.find_by_text("second").unwrap());
    assert_eq!(first.frame.x, 10.0);
    assert_eq!(first.frame.y, 10.0);
    assert!(
        (second.frame.y - (first.frame.y + first.frame.height + 8.0)).abs() <= 1.0,
        "second at {:?}, first at {:?}",
        second.frame,
        first.frame
    );
}

#[test]
fn row_places_children_horizontally() {
    let ui = app(|| {
        Row::new()
            .gap(6.0)
            .align(Align::Start)
            .child(Button::new("left"))
            .child(Button::new("right"))
            .into()
    });
    let left = ui.widget(ui.find_by_text("left").unwrap());
    let right = ui.widget(ui.find_by_text("right").unwrap());
    assert!(right.frame.x >= left.frame.x + left.frame.width + 5.0);
    assert_eq!(left.frame.y, right.frame.y);
}

#[test]
fn spacer_pushes_siblings_apart() {
    let ui = app(|| {
        Row::new()
            .child(Button::new("left"))
            .child(Spacer::new())
            .child(Button::new("right"))
            .into()
    });
    let right = ui.widget(ui.find_by_text("right").unwrap());
    // Window is 400 wide; the right button should hug the right edge.
    assert!(
        right.frame.x + right.frame.width >= 395.0,
        "right at {:?}",
        right.frame
    );
}

#[test]
fn scroll_content_and_parenting() {
    let ui = app(|| {
        Scroll::new(
            Column::new()
                .gap(4.0)
                .children((0..40).map(|i| Text::new(format!("row {i}")).into())),
        )
        .into()
    });
    let scroll = ui.only(WidgetKind::Scroll);
    let sw = ui.widget(scroll);
    let (_, content_h) = sw.scroll_content.expect("scroll content size set");
    assert!(
        content_h > 300.0,
        "40 rows should overflow the 300pt window; content height {content_h}"
    );
    // All labels are parented to the scroll's content area.
    for (id, w) in &ui.widgets {
        if w.kind == WidgetKind::Label {
            assert_eq!(
                w.parent,
                aluminium_core::NativeParent::ScrollContent(scroll),
                "label {id} has wrong parent"
            );
        }
    }
}

#[test]
fn percent_width_resolves_against_parent() {
    let ui = app(|| {
        Column::new()
            .align(Align::Start)
            .child(TextInput::new().width_percent(50.0).height(28.0))
            .into()
    });
    let input = ui.only(WidgetKind::TextInput);
    let w = ui.widget(input).frame.width;
    assert!(
        (w - 200.0).abs() <= 1.0,
        "expected ~200 (50% of 400), got {w}"
    );
}

#[test]
fn justify_space_between_spreads_children() {
    let ui = app(|| {
        Row::new()
            .justify(Justify::SpaceBetween)
            .align(Align::Start)
            .child(Button::new("A"))
            .child(Button::new("B"))
            .child(Button::new("C"))
            .into()
    });
    let a = ui.widget(ui.find_by_text("A").unwrap()).frame;
    let c = ui.widget(ui.find_by_text("C").unwrap()).frame;
    assert_eq!(a.x, 0.0);
    assert!(c.x + c.width >= 395.0, "C at {c:?}");
}

#[test]
fn wrapped_text_grows_vertically() {
    let long = "the quick brown fox jumps over the lazy dog ".repeat(6);
    let ui = app(move || Column::new().child(Text::new(long.clone()).wrap()).into());
    let label = ui.only(WidgetKind::Label);
    let f = ui.widget(label).frame;
    assert!(f.width <= 400.0, "wrapped label wider than window: {f:?}");
    assert!(f.height > 30.0, "wrapped label did not grow: {f:?}");
}

#[test]
fn margin_offsets_widget() {
    let ui = app(|| {
        Column::new()
            .align(Align::Start)
            .child(Button::new("m").margin(12.0))
            .into()
    });
    let b = ui.widget(ui.find_by_text("m").unwrap()).frame;
    assert_eq!((b.x, b.y), (12.0, 12.0));
}

#[test]
fn nested_scroll_shrinks_and_scrolls() {
    // Scroll nested under an intermediate Column (the todo-rs shape): the
    // viewport must shrink to the window, not blow the layout out to
    // content height.
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("Nested", || {
                Column::new()
                    .padding(10.0)
                    .gap(9.0)
                    .child(Text::new("header"))
                    .child(Scroll::new(Column::new().gap(4.0).children(
                        (0..30).map(|i| Text::new(format!("row {i}")).into()),
                    )))
                    .into()
            })
            .size(300.0, 200.0),
        ),
    );
    let scroll = ui.only(WidgetKind::Scroll);
    let frame = ui.widget(scroll).frame;
    let (_, content_h) = ui.widget(scroll).scroll_content.expect("content size");
    assert!(
        frame.height <= 200.0 - 10.0,
        "viewport must fit the window: {frame:?}"
    );
    assert!(
        content_h > frame.height,
        "content ({content_h}) must exceed viewport ({}) so scrolling activates",
        frame.height
    );
    // And it keeps adapting on resize.
    ui.resize(WindowId(1), 300.0, 150.0);
    let frame2 = ui.widget(scroll).frame;
    assert!(frame2.height < frame.height, "{frame2:?} !< {frame:?}");
}

#[test]
fn wrapping_label_in_row_actually_wraps() {
    let long = "alpha beta gamma delta epsilon zeta eta theta iota kappa".repeat(2);
    let ui = app(move || {
        Row::new()
            .gap(8.0)
            .child(Text::new(long.clone()).wrap().grow())
            .child(Button::new("side"))
            .into()
    });
    let label = ui.only(WidgetKind::Label);
    let f = ui.widget(label).frame;
    let button = ui.widget(ui.find_by_text("side").unwrap()).frame;
    assert!(
        f.width + button.width <= 400.0 + 1.0,
        "label + button must share the 400pt row: label {f:?}, button {button:?}"
    );
    assert!(f.height > 30.0, "label must have wrapped onto lines: {f:?}");
}

#[test]
fn dyn_swapping_scroll_away_restores_min_content_layout() {
    // Round-2 regression: once a Scroll existed inside a Dyn, ancestors kept
    // the relaxed (0) min-height forever, so the no-scroll variant laid out
    // differently from a fresh build and overlapped siblings.
    fn shape(with_scroll: impl Fn() -> bool + 'static) -> HeadlessUi {
        let cond = std::rc::Rc::new(with_scroll);
        HeadlessUi::new(
            App::new().window(
                Window::new("N", move || {
                    let cond = cond.clone();
                    Column::new()
                        .child(Dyn::new(move || {
                            let rows = || (0..20).map(|i| Text::new(format!("row {i}")).into());
                            if cond() {
                                Scroll::new(Column::new().children(rows())).into()
                            } else {
                                Column::new().children(rows()).into()
                            }
                        }))
                        .child(Button::new("toggle"))
                        .child(Text::new("footer"))
                        .into()
                })
                .size(400.0, 300.0),
            ),
        )
    }

    // Fresh build without a Scroll: footer sits below all content.
    let fresh = shape(|| false);
    let fresh_footer = fresh.widget(fresh.find_by_text("footer").unwrap()).frame;

    // Start WITH a Scroll, then swap it away.
    let cond = signal(true);
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("N", move || {
                Column::new()
                    .child(Dyn::new(move || {
                        let rows = || (0..20).map(|i| Text::new(format!("row {i}")).into());
                        if cond.get() {
                            Scroll::new(Column::new().children(rows())).into()
                        } else {
                            Column::new().children(rows()).into()
                        }
                    }))
                    .child(Button::new("toggle").on_click(move || cond.set(false)))
                    .child(Text::new("footer"))
                    .into()
            })
            .size(400.0, 300.0),
        ),
    );
    ui.click("toggle");
    let toggled_footer = ui.widget(ui.find_by_text("footer").unwrap()).frame;
    assert_eq!(
        toggled_footer, fresh_footer,
        "layout after removing the Scroll must equal a fresh no-scroll build"
    );
    // And no row may overlap the footer.
    for w in ui.widgets.values() {
        if w.text.starts_with("row ") {
            assert!(
                w.frame.y + w.frame.height <= toggled_footer.y + 1.0
                    || w.frame.y >= toggled_footer.y,
                "row at {:?} overlaps footer at {:?}",
                w.frame,
                toggled_footer
            );
        }
    }
}

#[test]
fn image_and_new_widgets_get_default_frames() {
    let ui = app(|| {
        Column::new()
            .align(Align::Start)
            .child(Image::new("logo.png").fit(ImageFit::Cover))
            .child(TextArea::new())
            .child(ProgressBar::new())
            .child(Select::new(["x"]))
            .into()
    });
    let image = ui.only(WidgetKind::Image);
    assert_eq!(ui.widget(image).source, "logo.png");
    assert_eq!(ui.widget(image).fit, ImageFit::Cover);
    assert_eq!(
        (ui.widget(image).frame.width, ui.widget(image).frame.height),
        (100.0, 100.0)
    );
    let area = ui.only(WidgetKind::TextArea);
    assert_eq!(
        (ui.widget(area).frame.width, ui.widget(area).frame.height),
        (240.0, 96.0)
    );
    let bar = ui.only(WidgetKind::ProgressBar);
    assert_eq!(
        (ui.widget(bar).frame.width, ui.widget(bar).frame.height),
        (180.0, 12.0)
    );
    let select = ui.only(WidgetKind::Select);
    // Select is text-measured: widest item plus the 32pt bezel/chevron
    // chrome, one line plus the 8pt vertical chrome tall. Heuristic
    // measurer at the 13pt default font: "x" is 8pt wide, a line is 19pt.
    assert_eq!(
        (
            ui.widget(select).frame.width,
            ui.widget(select).frame.height
        ),
        (40.0, 27.0)
    );
}

#[test]
fn radio_group_measures_one_row_per_item() {
    let ui = app(|| {
        Column::new()
            .align(Align::Start)
            .child(RadioGroup::new(["a", "bb", "ccc"]))
            .into()
    });
    let group = ui.only(WidgetKind::RadioGroup);
    let f = ui.widget(group).frame;
    // Heuristic measurer at the 13pt default font: 19pt line height. A row
    // is exactly one line tall (zero vertical chrome — the radio glyph rides
    // within the line box), rows are separated by the 8pt row gap, and the
    // width is the widest item (3 chars → 23pt) plus the 22pt glyph inset:
    // 3*19 + 2*8 = 73 tall, 23+22 = 45 wide.
    assert_eq!((f.width, f.height), (45.0, 73.0));
}

#[test]
fn divider_is_thin_and_stretches_per_parent_axis() {
    let ui = app(|| {
        Column::new()
            .child(Text::new("above"))
            .child(Divider::new())
            .child(
                Row::new()
                    .child(Button::new("left"))
                    .child(Divider::new())
                    .child(Button::new("right")),
            )
            .into()
    });
    let dividers: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(_, w)| w.kind == WidgetKind::Divider)
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(dividers.len(), 2);
    let (a, b) = (ui.widget(dividers[0]), ui.widget(dividers[1]));
    let (horizontal, vertical) = if a.frame.width >= a.frame.height {
        (a, b)
    } else {
        (b, a)
    };
    // In a Column: full width, 1pt tall (window is 400 wide).
    assert_eq!(horizontal.frame.height, 1.0);
    assert_eq!(horizontal.frame.width, 400.0);
    // In a Row: 1pt wide, full row height.
    assert_eq!(vertical.frame.width, 1.0);
    let left = ui.widget(ui.find_by_text("left").unwrap());
    assert_eq!(
        vertical.frame.height, left.frame.height,
        "row divider should stretch to the row's height"
    );
}

#[test]
fn switch_and_number_input_get_default_frames() {
    let ui = app(|| {
        Column::new()
            .align(Align::Start)
            .child(Switch::new())
            .child(NumberInput::new(0.0, 100.0))
            .into()
    });
    let sw = ui.only(WidgetKind::Switch);
    // NSSwitch's natural footprint; backends center the native control.
    assert_eq!(
        (ui.widget(sw).frame.width, ui.widget(sw).frame.height),
        (54.0, 24.0)
    );
    let input = ui.only(WidgetKind::NumberInput);
    // 24pt natural field height at the default font (TextInput's 180 wide
    // plus 20 for the arrow controls).
    assert_eq!(
        (ui.widget(input).frame.width, ui.widget(input).frame.height),
        (200.0, 24.0)
    );
}

#[test]
fn reserve_bold_dynamic_flip_emits_no_frame_changes() {
    let bold = signal(false);
    let core = UiCore::new(App::new().window(Window::new("bold", move || {
        Column::new()
            .child(
                Text::new("stable")
                    .dynamic_bold(move || bold.get())
                    .reserve_bold(),
            )
            .child(Button::new("toggle").on_click(move || bold.update(|value| *value = !*value)))
            .into()
    })));
    let init = core.init();
    let toggle = find_button(&init, "toggle");
    let batch = core.handle_event(Event::Clicked { id: toggle });
    assert!(batch.iter().any(|mutation| matches!(
        mutation,
        Mutation::SetProp {
            prop: aluminium_core::Prop::Bold(true),
            ..
        }
    )));
    assert!(
        !batch
            .iter()
            .any(|mutation| matches!(mutation, Mutation::SetFrame { .. })),
        "reserved bold metrics must keep every frame stable: {batch:?}"
    );
}

#[test]
fn text_min_lines_clamps_measured_height() {
    let ui = app(|| Text::new("one line").min_lines(3).into());
    let label = ui.only(WidgetKind::Label);
    assert_eq!(ui.widget(label).frame.height, 57.0);
}
