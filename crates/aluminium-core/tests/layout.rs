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
                .children((0..40).map(|i| Text::new(format!("row {i}")))),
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
                    .child(Scroll::new(
                        Column::new()
                            .gap(4.0)
                            .children((0..30).map(|i| Text::new(format!("row {i}")))),
                    ))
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

/// The height of a scroll view that is 200 points high, and of what it
/// scrolls, with `content` in it.
fn scrolled(content: impl Fn() -> View + 'static) -> (f32, f32) {
    let ui =
        HeadlessUi::new(App::new().window(
            Window::new("Heights", move || Scroll::new(content()).into()).size(300.0, 200.0),
        ));
    let scroll = ui.widget(ui.only(WidgetKind::Scroll));
    let content = scroll.scroll_content.expect("content size").1;
    (scroll.frame.height, content)
}

fn rows() -> Column {
    Column::new().children((0..3).map(|i| Text::new(format!("row {i}"))))
}

#[test]
fn a_height_in_points_is_not_shrunk_to_the_scroll_view() {
    assert_eq!(scrolled(|| rows().height(500.0).into()), (200.0, 500.0));
    assert_eq!(scrolled(|| rows().min_height(500.0).into()), (200.0, 500.0));
    // Through a host that has no layout of its own.
    let hosted = || Dyn::new(|| rows().height(500.0).into()).into();
    assert_eq!(scrolled(hosted), (200.0, 500.0));
}

#[test]
fn content_can_follow_the_height_of_the_scroll_view() {
    assert_eq!(
        scrolled(|| rows().height_percent(100.0).into()),
        (200.0, 200.0)
    );
    let limited = || rows().height(500.0).max_height(250.0).into();
    assert_eq!(scrolled(limited), (200.0, 250.0));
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
                            let rows = || (0..20).map(|i| Text::new(format!("row {i}")));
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
                        let rows = || (0..20).map(|i| Text::new(format!("row {i}")));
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

#[test]
fn unsupported_font_family_keeps_measuring_the_family_on_screen() {
    use aluminium_core::{FontFamily, Prop, Size, TextMeasurer, TextStyle};

    // Mono is twice as wide as System, and this backend does not render
    // MonoDigits, as AppKit does not render a family added after it.
    struct Stub;
    impl TextMeasurer for Stub {
        fn measure(&self, text: &str, style: &TextStyle, _: Option<f32>) -> Size {
            let per_char = if style.family == FontFamily::Mono {
                20.0
            } else {
                10.0
            };
            Size {
                width: per_char * text.len() as f32,
                height: 16.0,
            }
        }
        fn supports_family(&self, family: FontFamily) -> bool {
            family != FontFamily::MonoDigits
        }
    }

    let family = signal(FontFamily::Mono);
    let next = signal(Vec::<FontFamily>::new());
    let core = UiCore::new(App::new().window(Window::new("fonts", move || {
        Column::new()
            .child(Row::new().child(Dyn::new(move || {
                Text::new("abcd").font_family(family.get()).into()
            })))
            .child(Button::new("next").on_click(move || {
                let mut queue = next.get_untracked();
                family.set(queue.remove(0));
                next.set(queue);
            }))
            .into()
    })));
    core.set_measurer(Stub);
    let init = core.init();
    let label = init
        .iter()
        .find_map(|m| match m {
            Mutation::Create { id, props, .. } if props.contains(&Prop::Text("abcd".into())) => {
                Some(*id)
            }
            _ => None,
        })
        .expect("label created");
    let button = find_button(&init, "next");
    let width_in = |batch: &[Mutation]| {
        batch.iter().rev().find_map(|m| match m {
            Mutation::SetFrame { id, frame, .. } if *id == label => Some(frame.width),
            _ => None,
        })
    };
    // Labels add a 4pt inset to the measured text.
    assert_eq!(width_in(&init), Some(84.0), "Mono measures at 20pt a char");

    // Switching to an unsupported family: the prop still reaches the backend
    // (which reports and ignores it), but the label keeps its Mono width
    // because Mono is what stays on screen.
    next.set(vec![FontFamily::MonoDigits, FontFamily::System]);
    let batch = core.handle_event(Event::Clicked { id: button });
    assert!(batch.iter().any(|m| matches!(
        m,
        Mutation::SetProp { id, prop: Prop::FontFamily(FontFamily::MonoDigits), .. } if *id == label
    )));
    assert!(
        !batch.iter().any(|m| matches!(m, Mutation::Create { .. })),
        "the label is updated in place"
    );
    assert_eq!(
        width_in(&batch),
        None,
        "no relayout: the measured font is unchanged"
    );

    // A supported family is measured again.
    let batch = core.handle_event(Event::Clicked { id: button });
    assert_eq!(width_in(&batch), Some(44.0));
}

#[test]
fn unsupported_font_family_at_creation_measures_the_default_font() {
    use aluminium_core::{FontFamily, Size, TextMeasurer, TextStyle};

    struct Stub;
    impl TextMeasurer for Stub {
        fn measure(&self, text: &str, style: &TextStyle, _: Option<f32>) -> Size {
            let per_char = if style.family == FontFamily::System {
                10.0
            } else {
                20.0
            };
            Size {
                width: per_char * text.len() as f32,
                height: 16.0,
            }
        }
        fn supports_family(&self, family: FontFamily) -> bool {
            family != FontFamily::MonoDigits
        }
    }

    let core = UiCore::new(App::new().window(Window::new("fonts", || {
        Row::new()
            .child(Text::new("abcd").font_family(FontFamily::MonoDigits))
            .into()
    })));
    core.set_measurer(Stub);
    let init = core.init();
    let width = init.iter().find_map(|m| match m {
        Mutation::SetFrame { frame, .. } if frame.height == 16.0 => Some(frame.width),
        _ => None,
    });
    // The backend creates the label with its default (system) font and skips
    // the unsupported family, so the core measures the system font.
    assert_eq!(width, Some(44.0), "4 system chars plus the 4pt inset");
}

/// Mono is twice as wide as System; MonoDigits is unsupported.
fn created_label_width(label: Text) -> Option<f32> {
    use aluminium_core::{FontFamily, Size, TextMeasurer, TextStyle};

    struct Stub;
    impl TextMeasurer for Stub {
        fn measure(&self, text: &str, style: &TextStyle, _: Option<f32>) -> Size {
            let per_char = if style.family == FontFamily::Mono {
                20.0
            } else {
                10.0
            };
            Size {
                width: per_char * text.len() as f32,
                height: 16.0,
            }
        }
        fn supports_family(&self, family: FontFamily) -> bool {
            family != FontFamily::MonoDigits
        }
    }

    let label = std::cell::RefCell::new(Some(label));
    let core = UiCore::new(App::new().window(Window::new("fonts", move || {
        Row::new()
            .child(label.borrow_mut().take().expect("built once"))
            .into()
    })));
    core.set_measurer(Stub);
    core.init().iter().find_map(|m| match m {
        Mutation::SetFrame { frame, .. } if frame.height == 16.0 => Some(frame.width),
        _ => None,
    })
}

#[test]
fn mono_then_unsupported_family_at_creation_measures_mono() {
    use aluminium_core::FontFamily;
    let label = Text::new("abcd")
        .font_family(FontFamily::Mono)
        .font_family(FontFamily::MonoDigits);
    // The backend applies Mono and skips MonoDigits: 4 Mono chars + 4pt inset.
    assert_eq!(created_label_width(label), Some(84.0));
}

#[test]
fn unsupported_then_mono_family_at_creation_measures_mono() {
    use aluminium_core::FontFamily;
    let label = Text::new("abcd")
        .font_family(FontFamily::MonoDigits)
        .font_family(FontFamily::Mono);
    assert_eq!(created_label_width(label), Some(84.0));
}

/// Appliance: a web view or log view stayed 320pt wide in a column, and
/// its default height in a row, whatever space it was given. It takes all
/// of it unless told otherwise.
#[test]
fn a_web_view_and_a_log_view_fill_the_space_they_are_given() {
    use aluminium_core::view::{LogHandle, LogView, WebView};
    use aluminium_core::{Align, WidgetKind};
    type Make = fn(Option<(f32, f32)>, Option<Align>) -> View;
    fn web(size: Option<(f32, f32)>, align: Option<Align>) -> View {
        let mut v = WebView::new("about:blank");
        if let Some((w, h)) = size {
            v = v.width(w).height(h);
        }
        match align {
            Some(a) => v.align_self(a).into(),
            None => v.into(),
        }
    }
    fn log(size: Option<(f32, f32)>, align: Option<Align>) -> View {
        let mut v = LogView::new(&LogHandle::new());
        if let Some((w, h)) = size {
            v = v.width(w).height(h);
        }
        match align {
            Some(a) => v.align_self(a).into(),
            None => v.into(),
        }
    }
    let kinds: [(WidgetKind, Make, (f32, f32)); 2] = [
        (WidgetKind::WebView, web, (320.0, 240.0)),
        (WidgetKind::LogView, log, (320.0, 160.0)),
    ];
    for (kind, make, natural) in kinds {
        let size = |width: f32, view: &dyn Fn() -> View| {
            let root = std::cell::RefCell::new(Some(view()));
            let ui = HeadlessUi::new(
                App::new().window(
                    Window::new("t", move || root.borrow_mut().take().expect("built once"))
                        .size(width, 500.0),
                ),
            );
            let (id, _) = ui
                .widgets
                .iter()
                .find(|(_, w)| w.kind == kind)
                .expect("the view");
            let f = ui.absolute_frame(*id);
            (f.width, f.height)
        };
        for width in [200.0, 700.0] {
            assert_eq!(
                size(width, &|| make(None, None)),
                (width, 500.0),
                "{kind:?}"
            );
            assert_eq!(
                size(width, &|| Column::new().child(make(None, None)).into()),
                (width, 500.0),
                "{kind:?} in a column"
            );
            assert_eq!(
                size(width, &|| Row::new().grow().child(make(None, None)).into()),
                (width, 500.0),
                "{kind:?} in a row"
            );
        }
        // The overrides: a size of its own, and not stretching.
        assert_eq!(
            size(700.0, &|| Column::new()
                .child(Column::new().child(make(Some((300.0, 90.0)), None)))
                .into()),
            (300.0, 90.0),
            "{kind:?} with a size"
        );
        assert_eq!(
            size(700.0, &|| Column::new()
                .child(Column::new().child(make(None, Some(Align::Start))))
                .into()),
            natural,
            "{kind:?} not stretched, in content-sized space: its natural size"
        );
        // In a scroll view there is no height to fill: its natural one,
        // at the width there is.
        assert_eq!(
            size(700.0, &|| Scroll::new(
                Column::new()
                    .child(make(None, None))
                    .child(Text::new("tall").height(900.0))
            )
            .into()),
            (700.0, natural.1),
            "{kind:?} in a scroll view"
        );
        // Under a header in nested columns it takes what is left, however
        // little: nothing overflows the window.
        assert_eq!(
            size(200.0, &|| Column::new()
                .child(
                    Column::new()
                        .grow()
                        .child(Text::new("header").min_height(450.0))
                        .child(make(None, None))
                )
                .into()),
            (200.0, 50.0),
            "{kind:?} under a header"
        );
    }
}

/// Appliance: `.padding()` on a `Text` made its frame bigger but left the
/// text in the frame's corner, so it looked ignored. The text is inset by
/// it: the widget's frame is the box less the padding.
#[test]
fn padding_on_text_insets_it() {
    use aluminium_core::Edges;
    let edges = Edges {
        left: 20.0,
        top: 6.0,
        right: 10.0,
        bottom: 14.0,
    };
    let plain = app(|| {
        Column::new()
            .align(Align::Start)
            .child(Text::new("note"))
            .child(Text::new("next"))
            .into()
    });
    let frame = |ui: &HeadlessUi, text: &str| ui.widget(ui.find_by_text(text).unwrap()).frame;
    let natural = frame(&plain, "note");
    let ui = app(move || {
        Column::new()
            .align(Align::Start)
            .child(Text::new("note").padding(edges))
            .child(Text::new("next"))
            .into()
    });
    let note = frame(&ui, "note");
    assert_eq!((note.x, note.y), (20.0, 6.0));
    assert_eq!((note.width, note.height), (natural.width, natural.height));
    assert_eq!(frame(&ui, "next").y, 6.0 + natural.height + 14.0);

    // Stretched and wrapping: the text wraps in the width less the
    // padding, and takes the height that needs.
    let long = "words that wrap ".repeat(20);
    let (a, b) = (long.clone(), long.clone());
    let wrapped = |width: f32, text: String, padding: f32| {
        let t = text.clone();
        let ui = HeadlessUi::new(
            App::new().window(
                Window::new("t", move || {
                    Column::new()
                        .child(Text::new(t.clone()).wrap().padding(padding))
                        .into()
                })
                .size(width, 900.0),
            ),
        );
        frame(&ui, &text)
    };
    let inset = wrapped(300.0, a, 30.0);
    let same = wrapped(240.0, b, 0.0);
    assert_eq!((inset.x, inset.y), (30.0, 30.0));
    assert_eq!((inset.width, inset.height), (same.width, same.height));
}

/// A padded text's first baseline is its text's, so it lines up with the
/// plain text beside it.
#[test]
fn a_padded_texts_baseline_is_its_texts() {
    let ui = app(|| {
        Row::new()
            .align(Align::Baseline)
            .child(Text::new("padded").padding(9.0))
            .child(Text::new("plain"))
            .child(Button::new("Go"))
            .into()
    });
    let y = |text: &str| ui.widget(ui.find_by_text(text).unwrap()).frame.y;
    assert_eq!(y("padded"), 9.0);
    assert_eq!(y("plain"), 9.0);
}

/// An app can write a grid's cell out: every field of `GridItem` is public.
#[test]
fn a_grid_item_is_built_from_its_public_fields() {
    use aluminium_core::components::layout::GridItem;
    let item = GridItem {
        content: Text::new("cell").into(),
        span: 2,
        row_span: 1,
        behind: false,
        justify: None,
        align: None,
    };
    assert_eq!(item.span, 2);
}
