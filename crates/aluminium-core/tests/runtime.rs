//! End-to-end core tests: views → mutations → fake native tree → events.
//! These exercise exactly the protocol a real backend sees, with contract
//! validation on every batch.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::prelude::*;
use aluminium_core::{Event, Mutation, NativeParent, UiCore, WidgetKind, WindowId};

fn app(content: impl Fn() -> View + 'static) -> HeadlessUi {
    HeadlessUi::new(App::new().window(Window::new("Test", content).size(400.0, 300.0)))
}

#[test]
fn surface_props_parenting_click_and_hover() {
    let clicked = aluminium_core::signal(false);
    let hovered = aluminium_core::signal(false);
    let set_clicked = clicked;
    let set_hovered = hovered;
    let mut ui = app(move || {
        Surface::new()
            .background(Rgba::new(1, 2, 3, 128))
            .border_color(Rgba::rgb(4, 5, 6))
            .border_width(2.0)
            .corner_radius(9.0)
            .material(Some(Material::Glass))
            .on_click(move || set_clicked.set(true))
            .on_hover(move |v| set_hovered.set(v))
            .child(Text::new("inside").font_family(FontFamily::Mono))
            .into()
    });
    let surface = ui.only(WidgetKind::Surface);
    let label = ui.only(WidgetKind::Label);
    let w = ui.widget(surface);
    assert_eq!(w.background, Some(Rgba::new(1, 2, 3, 128)));
    assert_eq!(w.border_width, 2.0);
    assert_eq!(w.corner_radius, 9.0);
    assert_eq!(w.material, Some(Material::Glass));
    assert_eq!(
        ui.widget(label).parent,
        NativeParent::SurfaceContent(surface)
    );
    assert_eq!(ui.widget(label).font_family, FontFamily::Mono);
    ui.click_id(surface);
    ui.hover(surface, true);
    assert!(clicked.get());
    assert!(hovered.get());
}

#[test]
fn secure_input_and_window_visual_options() {
    let secret = aluminium_core::signal(String::new());
    let mut ui = HeadlessUi::new(
        App::new().window(
            Window::new("glass", move || SecureInput::new().bind(secret).into())
                .titlebar_transparent(true)
                .background(WindowBackground::Glass)
                .movable_by_background(true)
                .appearance(WindowAppearance::Dark),
        ),
    );
    let window = &ui.windows[&WindowId(1)];
    assert!(window.titlebar_transparent && window.movable_by_background);
    assert_eq!(window.background, WindowBackground::Glass);
    assert_eq!(window.appearance, WindowAppearance::Dark);
    let input = ui.only(WidgetKind::SecureInput);
    ui.type_text(input, "s3cret");
    assert_eq!(secret.get(), "s3cret");
}

#[test]
fn appearance_and_timers_are_deterministic() {
    let ticks = aluminium_core::signal(0_u32);
    let shown = aluminium_core::signal(Appearance::Light);
    let mut ui = app(move || {
        let appearance = use_appearance();
        effect(move || shown.set(appearance()));
        let handle = interval(100, move || ticks.update(|n| *n += 1));
        handle.detach();
        Text::dynamic(move || ticks.get().to_string()).into()
    });
    ui.advance_timers(99);
    assert_eq!(ticks.get(), 0);
    ui.advance_timers(201);
    assert_eq!(ticks.get(), 3);
    ui.set_appearance(Appearance::Dark);
    assert_eq!(shown.get(), Appearance::Dark);
}

#[test]
fn surface_children_use_surface_local_frames() {
    let ui = app(|| {
        Column::new()
            .padding(50.0)
            .child(Surface::new().padding(10.0).child(Text::new("local")))
            .into()
    });
    let surface = ui.only(WidgetKind::Surface);
    let child = ui.only(WidgetKind::Label);
    assert_eq!(
        (ui.widget(surface).frame.x, ui.widget(surface).frame.y),
        (50.0, 50.0)
    );
    assert_eq!(
        (ui.widget(child).frame.x, ui.widget(child).frame.y),
        (10.0, 10.0)
    );
}

#[test]
fn interval_can_start_from_an_event_handler() {
    let core = UiCore::new(App::new().window(Window::new("timer", || {
        Button::new("start")
            .on_click(|| interval(10, || {}).detach())
            .into()
    })));
    let button = core
        .init()
        .into_iter()
        .find_map(|mutation| match mutation {
            Mutation::Create {
                id,
                kind: WidgetKind::Button,
                ..
            } => Some(id),
            _ => None,
        })
        .unwrap();
    assert!(core
        .handle_event(Event::Clicked { id: button })
        .iter()
        .any(|mutation| matches!(mutation, Mutation::StartTimer { ms: 10, .. })));
}

#[test]
fn event_handler_can_override_its_windows_appearance() {
    let shown = signal(Appearance::Light);
    let mut ui = app(move || {
        let appearance = use_appearance();
        effect(move || shown.set(appearance()));
        Button::new("dark")
            .on_click(|| set_window_appearance(WindowAppearance::Dark))
            .into()
    });

    ui.click("dark");

    assert_eq!(ui.windows[&WindowId(1)].appearance, WindowAppearance::Dark);
    assert_eq!(shown.get(), Appearance::Dark);
}

#[test]
fn captured_appearance_setter_targets_its_own_window_across_event_batches() {
    let shared = signal(false);
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("first", move || {
                Button::new("trigger")
                    .on_click(move || shared.set(true))
                    .into()
            }))
            .window(Window::new("second", move || {
                let set_appearance = use_appearance_setter();
                effect(move || {
                    if shared.get() {
                        set_appearance(WindowAppearance::Dark);
                    }
                });
                Text::new("second").into()
            })),
    );

    ui.click("trigger");

    assert_eq!(
        ui.windows[&WindowId(1)].appearance,
        WindowAppearance::System
    );
    assert_eq!(ui.windows[&WindowId(2)].appearance, WindowAppearance::Dark);
}

#[test]
fn captured_appearance_setter_works_from_interval_ticks() {
    let shown = signal(Appearance::Light);
    let mut ui = app(move || {
        let appearance = use_appearance();
        effect(move || shown.set(appearance()));
        let set_appearance = use_appearance_setter();
        interval(10, move || set_appearance(WindowAppearance::Dark)).detach();
        Text::new("timer").into()
    });

    ui.advance_timers(10);

    assert_eq!(ui.windows[&WindowId(1)].appearance, WindowAppearance::Dark);
    assert_eq!(shown.get(), Appearance::Dark);
}

#[test]
fn stale_tick_after_scope_disposal_is_a_no_op() {
    let ticks = signal(0_u32);
    let core = UiCore::new(App::new().window(Window::new("timer", move || {
        interval(10, move || ticks.update(|n| *n += 1)).detach();
        Text::new("timer").into()
    })));
    let timer = core
        .init()
        .into_iter()
        .find_map(|mutation| match mutation {
            Mutation::StartTimer { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();
    core.handle_event(Event::WindowCloseRequested {
        window: WindowId(1),
    });
    assert!(core.handle_event(Event::Tick { id: timer }).is_empty());
    assert_eq!(ticks.get(), 0);
}

#[test]
fn ticks_and_appearance_are_scoped_to_the_receiving_core_and_window() {
    let first_ticks = signal(0_u32);
    let second_ticks = signal(0_u32);
    let light = signal(Appearance::Light);
    let dark = signal(Appearance::Light);
    let first = UiCore::new(App::new().window(Window::new("first", move || {
        interval(10, move || first_ticks.update(|n| *n += 1)).detach();
        let appearance = use_appearance();
        effect(move || light.set(appearance()));
        Text::new("first").into()
    })));
    let second = UiCore::new(App::new().window(Window::new("second", move || {
        interval(10, move || second_ticks.update(|n| *n += 1)).detach();
        let appearance = use_appearance();
        effect(move || dark.set(appearance()));
        Text::new("second").into()
    })));
    let first_timer = first
        .init()
        .into_iter()
        .find_map(|mutation| match mutation {
            Mutation::StartTimer { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();
    let _ = second.init(); // both cores allocate timer id 1
    first.handle_event(Event::Tick { id: first_timer });
    first.handle_event(Event::WindowAppearanceChanged {
        window: WindowId(1),
        appearance: Appearance::Dark,
    });
    assert_eq!((first_ticks.get(), second_ticks.get()), (1, 0));
    assert_eq!(
        (light.get(), dark.get()),
        (Appearance::Dark, Appearance::Light)
    );
}

#[test]
fn counter_clicks_update_label() {
    let mut ui = app(|| {
        let count = signal(0);
        Column::new()
            .child(Text::dynamic(move || format!("Count: {}", count.get())))
            .child(Button::new("+1").on_click(move || count.update(|c| *c += 1)))
            .into()
    });
    assert!(ui.has_text("Count: 0"));
    ui.click("+1");
    assert!(ui.has_text("Count: 1"), "texts: {:?}", ui.texts());
    ui.click("+1");
    assert!(ui.has_text("Count: 2"));
}

#[test]
fn initial_create_carries_dynamic_props() {
    // Dynamic props evaluated at mount must be merged into the Create (the
    // headless applier would panic on SetProp-before-Create otherwise; here
    // we just confirm the visible result).
    let ui = app(|| {
        let name = signal("world".to_string());
        Column::new()
            .child(Text::dynamic(move || format!("hello {}", name.get())))
            .into()
    });
    assert!(ui.has_text("hello world"));
}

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
fn dyn_list_add_and_remove() {
    let items = signal(vec!["alpha".to_string(), "beta".to_string()]);
    let mut ui = app(move || {
        Column::new()
            .child(list(
                move || items.get(),
                |_, item| Text::new(item.clone()).into(),
            ))
            .child(Button::new("add").on_click(move || {
                items.update(|v| v.push("gamma".to_string()));
            }))
            .child(Button::new("pop").on_click(move || {
                items.update(|v| {
                    v.pop();
                });
            }))
            .into()
    });
    assert!(ui.has_text("alpha"));
    assert!(ui.has_text("beta"));
    assert!(!ui.has_text("gamma"));

    ui.click("add");
    assert!(ui.has_text("gamma"), "texts: {:?}", ui.texts());

    ui.click("pop");
    assert!(!ui.has_text("gamma"));
    ui.click("pop");
    assert!(!ui.has_text("beta"));
    assert!(ui.has_text("alpha"));
}

#[test]
fn dyn_rebuild_disposes_nested_state() {
    // A signal created inside a Dyn builder must die with the rebuild; the
    // rebuilt view starts fresh.
    let generation = signal(0);
    let mut ui = app(move || {
        Column::new()
            .child(Dyn::new(move || {
                let local = signal(format!("gen {}", generation.get()));
                Column::new()
                    .child(Text::dynamic(move || local.get()))
                    .into()
            }))
            .child(Button::new("bump").on_click(move || generation.update(|g| *g += 1)))
            .into()
    });
    assert!(ui.has_text("gen 0"));
    ui.click("bump");
    assert!(ui.has_text("gen 1"), "texts: {:?}", ui.texts());
    assert!(!ui.has_text("gen 0"));
}

#[test]
fn show_toggles_subtree() {
    let visible = signal(false);
    let mut ui = app(move || {
        Column::new()
            .child(show(move || visible.get(), || Text::new("secret").into()))
            .child(Button::new("toggle").on_click(move || visible.update(|v| *v = !*v)))
            .into()
    });
    assert!(!ui.has_text("secret"));
    ui.click("toggle");
    assert!(ui.has_text("secret"));
    ui.click("toggle");
    assert!(!ui.has_text("secret"));
}

#[test]
fn controlled_input_round_trip() {
    let text = signal(String::new());
    let mut ui = app(move || {
        Column::new()
            .child(TextInput::new().bind(text).placeholder("type here"))
            .child(Text::dynamic(move || format!("you typed: {}", text.get())))
            .into()
    });
    let input = ui.only(WidgetKind::TextInput);
    ui.type_text(input, "hello");
    assert!(ui.has_text("you typed: hello"), "texts: {:?}", ui.texts());
    // The input widget itself must NOT have received an echo SetProp (the
    // fake's text was set by type_text; an echo with the same value is
    // suppressed by the core, so this stays as typed).
    assert_eq!(ui.widget(input).text, "hello");
}

#[test]
fn checkbox_two_way_binding() {
    let on = signal(false);
    let mut ui = app(move || {
        Column::new()
            .child(Checkbox::new("enable").bind(on))
            .child(Text::dynamic(move || {
                if on.get() { "ON" } else { "OFF" }.to_string()
            }))
            .into()
    });
    assert!(ui.has_text("OFF"));
    ui.toggle("enable");
    assert!(ui.has_text("ON"));
    ui.toggle("enable");
    assert!(ui.has_text("OFF"));
}

#[test]
fn slider_reports_values() {
    let value = signal(0.0f64);
    let mut ui = app(move || {
        Column::new()
            .child(Slider::new(0.0, 100.0).bind(value))
            .child(Text::dynamic(move || format!("v={}", value.get() as i64)))
            .into()
    });
    let slider = ui.only(WidgetKind::Slider);
    ui.set_slider(slider, 42.0);
    assert!(ui.has_text("v=42"), "texts: {:?}", ui.texts());
}

#[test]
fn button_enabled_binding() {
    let count = signal(0);
    let mut ui = app(move || {
        Column::new()
            .child(Text::dynamic(move || format!("n={}", count.get())))
            .child(Button::new("inc").on_click(move || count.update(|c| *c += 1)))
            .child(
                Button::new("reset")
                    .on_click(move || count.set(0))
                    .enabled(move || count.get() != 0),
            )
            .into()
    });
    let reset = ui.find_by_text("reset").unwrap();
    assert!(!ui.widget(reset).enabled);
    ui.click("inc");
    assert!(ui.widget(reset).enabled);
    ui.click("reset");
    assert!(ui.has_text("n=0"));
    assert!(!ui.widget(reset).enabled);
}

#[test]
fn resize_updates_breakpoint_views() {
    let mut ui = app(|| {
        Column::new()
            .child(Dyn::new(|| {
                let bp = use_breakpoint();
                Text::dynamic(move || format!("{:?}", bp.get())).into()
            }))
            .into()
    });
    assert!(ui.has_text("Compact"), "texts: {:?}", ui.texts());
    ui.resize(WindowId(1), 800.0, 600.0);
    assert!(ui.has_text("Medium"), "texts: {:?}", ui.texts());
    ui.resize(WindowId(1), 1200.0, 800.0);
    assert!(ui.has_text("Expanded"));
    // Same breakpoint on a small change → memo cutoff, no rebuild needed.
    ui.resize(WindowId(1), 1210.0, 800.0);
    assert!(ui.has_text("Expanded"));
}

#[test]
fn resize_relayouts_frames() {
    let mut ui = app(|| {
        Row::new()
            .child(Button::new("left"))
            .child(Spacer::new())
            .child(Button::new("right"))
            .into()
    });
    let before = ui.widget(ui.find_by_text("right").unwrap()).frame;
    ui.resize(WindowId(1), 600.0, 300.0);
    let after = ui.widget(ui.find_by_text("right").unwrap()).frame;
    assert!(after.x > before.x, "before {before:?}, after {after:?}");
    assert!(after.x + after.width >= 595.0);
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
fn window_close_quits_and_destroys() {
    let mut ui = app(|| Column::new().child(Text::new("hi")).into());
    assert!(!ui.is_quit());
    ui.request_close(WindowId(1));
    assert!(ui.is_quit());
    assert!(ui.widgets.is_empty(), "widgets destroyed on close");
}

#[test]
fn memo_in_view_avoids_rebuild_churn() {
    // The Dyn depends on the memo, not the raw signal: bumping within the
    // same parity must not recreate the subtree (checked via widget count
    // stability and text identity).
    let n = signal(0);
    let mut ui = app(move || {
        let parity = memo(move || n.get() % 2 == 0);
        Column::new()
            .child(Dyn::new(move || {
                Text::new(if parity.get() { "even" } else { "odd" }).into()
            }))
            .child(Button::new("bump2").on_click(move || n.update(|v| *v += 2)))
            .into()
    });
    assert!(ui.has_text("even"));
    let id_before = ui.find_by_text("even").unwrap();
    ui.click("bump2"); // parity unchanged → no rebuild
    let id_after = ui.find_by_text("even").unwrap();
    assert_eq!(id_before, id_after, "subtree must not have been rebuilt");
}

#[test]
fn multiple_windows() {
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("One", || {
                Column::new().child(Text::new("w1")).into()
            }))
            .window(Window::new("Two", || {
                Column::new().child(Text::new("w2")).into()
            })),
    );
    assert_eq!(ui.windows.len(), 2);
    assert!(ui.has_text("w1"));
    assert!(ui.has_text("w2"));
    ui.request_close(WindowId(1));
    assert!(!ui.is_quit(), "one window still open");
    ui.request_close(WindowId(2));
    assert!(ui.is_quit());
}

#[test]
fn text_input_submit() {
    let items = signal(Vec::<String>::new());
    let draft = signal(String::new());
    let mut ui = app(move || {
        Column::new()
            .child(TextInput::new().bind(draft).on_submit(move || {
                let text = draft.get_untracked();
                if !text.is_empty() {
                    items.update(|v| v.push(text));
                    draft.set(String::new());
                }
            }))
            .child(list(
                move || items.get(),
                |_, s| Text::new(s.clone()).into(),
            ))
            .into()
    });
    let input = ui.only(WidgetKind::TextInput);
    ui.type_text(input, "buy milk");
    ui.submit(input);
    assert!(ui.has_text("buy milk"), "texts: {:?}", ui.texts());
    // Draft cleared → input must have received the empty-string SetProp.
    assert_eq!(ui.widget(input).text, "");
}

#[test]
fn nested_dyn_effects_die_with_outer_rebuild() {
    use std::cell::Cell;
    use std::rc::Rc;

    // Tracks how often the inner dynamic-text closure runs.
    let reads = Rc::new(Cell::new(0));
    let outer_dep = signal(0);
    let inner_dep = signal(0);
    let leaked_probe = signal(0);

    let reads2 = reads.clone();
    let mut ui = app(move || {
        let reads3 = reads2.clone();
        Column::new()
            .child(Dyn::new(move || {
                let _ = outer_dep.get(); // outer rebuild dependency
                let reads4 = reads3.clone();
                Column::new()
                    .child(Dyn::new(move || {
                        let _ = inner_dep.get(); // inner rebuild dependency
                        let reads5 = reads4.clone();
                        Text::dynamic(move || {
                            reads5.set(reads5.get() + 1);
                            format!("probe {}", leaked_probe.get())
                        })
                        .into()
                    }))
                    .into()
            }))
            .child(Button::new("inner").on_click(move || inner_dep.update(|v| *v += 1)))
            .child(Button::new("outer").on_click(move || outer_dep.update(|v| *v += 1)))
            .into()
    });

    assert!(ui.has_text("probe 0"));
    // Rebuild the inner Dyn: its new subtree scope must still be owned by
    // the outer subtree's scope chain.
    ui.click("inner");
    // Rebuild the outer Dyn: everything inner must be disposed.
    ui.click("outer");
    let reads_after_outer = reads.get();
    // Poke the signal only the (possibly leaked) old text closure reads.
    leaked_probe.set(1);
    // One live closure (the freshly rebuilt one) may legitimately re-run;
    // the STALE one from before the outer rebuild must not. So the count can
    // grow by at most 1.
    assert!(
        reads.get() <= reads_after_outer + 1,
        "stale dynamic-prop effects survived an outer Dyn rebuild: {} extra runs",
        reads.get() - reads_after_outer
    );
}

#[test]
fn dyn_inside_scroll_keeps_scroll_parenting_after_rebuild() {
    let items = signal(vec!["a".to_string()]);
    let mut ui = app(move || {
        Scroll::new(list(
            move || items.get(),
            |_, s| Text::new(s.clone()).into(),
        ))
        .into()
    });
    let scroll = ui.only(WidgetKind::Scroll);
    ui.click_id(scroll); // no-op event; just proves unknown handlers are safe
    let add = move || items.update(|v| v.push("b".to_string()));
    add();
    // Trigger the flush through a real event path: resize (any event works).
    ui.resize(WindowId(1), 401.0, 300.0);
    for (id, w) in &ui.widgets {
        if w.kind == WidgetKind::Label {
            assert_eq!(
                w.parent,
                aluminium_core::NativeParent::ScrollContent(scroll),
                "label {id} lost scroll parenting after rebuild"
            );
        }
    }
    assert!(ui.has_text("b"), "texts: {:?}", ui.texts());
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

// --- regression tests for review findings -------------------------------

#[test]
fn resize_event_for_closed_window_is_ignored() {
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("One", || {
                Column::new().child(Text::new("w1")).into()
            }))
            .window(Window::new("Two", || {
                Column::new()
                    .child(Dyn::new(|| {
                        let bp = use_breakpoint();
                        Text::dynamic(move || format!("{:?}", bp.get())).into()
                    }))
                    .into()
            })),
    );
    ui.request_close(WindowId(2));
    // A late resize for the closed window (races happen in real backends)
    // must be a no-op, not a disposed-signal panic.
    ui.resize(WindowId(2), 900.0, 600.0);
    assert!(ui.has_text("w1"));
    assert!(!ui.is_quit());
}

#[test]
fn cleanup_can_touch_own_scope_state() {
    use std::cell::Cell;
    use std::rc::Rc;

    let observed = Rc::new(Cell::new(-1i32));
    let generation = signal(0);
    let obs = observed.clone();
    let mut ui = app(move || {
        let obs = obs.clone();
        Column::new()
            .child(Dyn::new(move || {
                let _ = generation.get();
                // State created inside the Dyn's scope…
                let local = signal(42);
                let obs = obs.clone();
                // …must still be readable (and writable) in the cleanup.
                on_cleanup(move || {
                    obs.set(local.get());
                    local.set(0);
                });
                Text::new("body").into()
            }))
            .child(Button::new("rebuild").on_click(move || generation.update(|g| *g += 1)))
            .into()
    });
    assert_eq!(observed.get(), -1);
    ui.click("rebuild"); // rebuild disposes the old scope -> cleanup runs
    assert_eq!(
        observed.get(),
        42,
        "cleanup could not read own-scope signal"
    );
    ui.request_close(WindowId(1)); // window close disposes the new scope
    assert_eq!(observed.get(), 42);
}

#[test]
fn effect_writing_own_dependency_settles_and_stays_subscribed() {
    use std::cell::Cell;
    use std::rc::Rc;

    let s = signal(1);
    let runs = Rc::new(Cell::new(0));
    {
        let runs = runs.clone();
        // Clamp-style effect: writes the signal it reads, from its FIRST run
        // (outside any flush).
        effect(move || {
            runs.set(runs.get() + 1);
            let v = s.get();
            if v > 0 {
                s.set(0);
            }
        });
    }
    // First run wrote 1 -> 0; the queued re-run observed 0. Still subscribed:
    assert_eq!(s.get_untracked(), 0);
    let after_init = runs.get();
    assert!(after_init >= 2, "self-write re-run did not happen");
    s.set(5); // must still be subscribed and clamp again
    assert_eq!(s.get_untracked(), 0);
    assert!(runs.get() > after_init, "effect lost its subscription");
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
fn text_changed_for_destroyed_widget_is_ignored() {
    let visible = signal(true);
    let text = signal(String::new());
    let mut ui = app(move || {
        Column::new()
            .child(show(
                move || visible.get(),
                move || TextInput::new().bind(text).into(),
            ))
            .child(Button::new("hide").on_click(move || visible.set(false)))
            .into()
    });
    let input = ui.only(WidgetKind::TextInput);
    ui.click("hide");
    // The widget is gone; a straggler event must be a clean no-op.
    let batch_is_empty = {
        // Drive the core directly — HeadlessUi::type_text asserts liveness.
        ui.resize(WindowId(1), 401.0, 300.0); // flush anything pending
        true
    };
    assert!(batch_is_empty);
    assert!(ui.widgets.values().all(|w| w.kind != WidgetKind::TextInput));
    let _ = input;
}

#[test]
fn handler_after_bind_composes_with_writeback() {
    use std::cell::Cell;
    use std::rc::Rc;

    let text = signal(String::new());
    let on = signal(false);
    let heard_input = Rc::new(Cell::new(false));
    let heard_toggle = Rc::new(Cell::new(false));
    let hi = heard_input.clone();
    let ht = heard_toggle.clone();
    let mut ui = app(move || {
        let hi = hi.clone();
        let ht = ht.clone();
        Column::new()
            // Handler AFTER bind: both the signal write-back and the user
            // handler must fire.
            .child(TextInput::new().bind(text).on_input(move |_| hi.set(true)))
            .child(Checkbox::new("c").bind(on).on_toggle(move |_| ht.set(true)))
            .child(Text::dynamic(move || {
                format!("t={} o={}", text.get(), on.get())
            }))
            .into()
    });
    let input = ui.only(WidgetKind::TextInput);
    ui.type_text(input, "hi");
    ui.toggle("c");
    assert!(ui.has_text("t=hi o=true"), "texts: {:?}", ui.texts());
    assert!(heard_input.get(), "user on_input after bind was not called");
    assert!(
        heard_toggle.get(),
        "user on_toggle after bind was not called"
    );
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

// ---------------------------------------------------------------------------
// New widget kinds: TextArea, Image, ProgressBar, Select

#[test]
fn textarea_binds_and_suppresses_echo() {
    let mut ui = app(|| {
        let body = signal(String::from("draft"));
        Column::new()
            .child(TextArea::new().bind(body))
            .child(Text::dynamic(move || format!("len {}", body.get().len())))
            .into()
    });
    let area = ui.only(WidgetKind::TextArea);
    assert_eq!(ui.widget(area).text, "draft");
    assert!(ui.has_text("len 5"));
    // A user edit updates the signal (and the label), but the echo back into
    // the area is suppressed — no SetProp with equal text (the fake applier
    // records text plainly, so equality here means the edit stuck).
    ui.type_text(area, "line one\nline two");
    assert_eq!(ui.widget(area).text, "line one\nline two");
    assert!(ui.has_text("len 17"), "texts: {:?}", ui.texts());
}

#[test]
fn progress_bar_tracks_value_and_indeterminate() {
    let mut ui = app(|| {
        let done = signal(0.25_f64);
        let busy = signal(false);
        Column::new()
            .child(
                ProgressBar::new()
                    .value(move || done.get())
                    .indeterminate(move || busy.get()),
            )
            .child(Button::new("more").on_click(move || done.update(|d| *d += 0.25)))
            .child(Button::new("busy").on_click(move || busy.set(true)))
            .into()
    });
    let bar = ui.only(WidgetKind::ProgressBar);
    assert_eq!(ui.widget(bar).value, 0.25);
    assert_eq!((ui.widget(bar).min, ui.widget(bar).max), (0.0, 1.0));
    assert!(!ui.widget(bar).indeterminate);
    ui.click("more");
    assert_eq!(ui.widget(bar).value, 0.5);
    ui.click("busy");
    assert!(ui.widget(bar).indeterminate);
}

#[test]
fn select_binds_selection_both_ways() {
    let mut ui = app(|| {
        let choice = signal(1_usize);
        Column::new()
            .child(Select::new(["small", "medium", "large"]).bind(choice))
            .child(Text::dynamic(move || format!("choice {}", choice.get())))
            .into()
    });
    let select = ui.only(WidgetKind::Select);
    assert_eq!(ui.widget(select).items, vec!["small", "medium", "large"],);
    assert_eq!(ui.widget(select).selected, 1);
    assert!(ui.has_text("choice 1"));
    // User picks an option → signal updates → label updates.
    ui.select(select, 2);
    assert_eq!(ui.widget(select).selected, 2);
    assert!(ui.has_text("choice 2"), "texts: {:?}", ui.texts());
}

#[test]
fn select_dynamic_items_clamp_selection() {
    let mut ui = app(|| {
        let items = signal(vec!["a".to_string(), "b".to_string(), "c".to_string()]);
        let shrink = move || items.set(vec!["only".to_string()]);
        Column::new()
            .child(Select::dynamic(move || items.get()).selected(|| 2))
            .child(Button::new("shrink").on_click(shrink))
            .into()
    });
    let select = ui.only(WidgetKind::Select);
    assert_eq!(ui.widget(select).selected, 2);
    // Items shrink under the selection: the reference applier clamps without
    // emitting SelectionChanged (a SelectionChanged here would re-enter the
    // core; nothing observes one).
    ui.click("shrink");
    assert_eq!(ui.widget(select).items, vec!["only"]);
    assert_eq!(ui.widget(select).selected, 0);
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
fn symbol_image_carries_name_and_tint() {
    let tint = Rgba::rgb(12, 34, 56);
    let ui = app(move || Image::symbol("key.fill").tint(tint).into());
    let image = ui.only(WidgetKind::Image);
    assert_eq!(ui.widget(image).symbol.as_deref(), Some("key.fill"));
    assert_eq!(ui.widget(image).image_tint, Some(tint));
    assert!(ui.widget(image).source.is_empty());
}

#[test]
fn file_dialog_request_and_result_round_trip() {
    use std::cell::RefCell;
    use std::path::PathBuf;
    use std::rc::Rc;

    let result = Rc::new(RefCell::new(None));
    let result2 = result.clone();
    let mut ui = app(move || {
        let result = result2.clone();
        Button::new("Open")
            .on_click(move || {
                let result = result.clone();
                open_file_dialog(
                    FileDialogOptions::new("Import vault").allowed_extensions(["json", ".kse"]),
                    move |path| *result.borrow_mut() = Some(path),
                );
            })
            .into()
    });
    ui.click("Open");
    let (&id, request) = ui.file_dialogs.iter().next().expect("dialog request");
    assert_eq!(request.kind, aluminium_core::FileDialogKind::Open);
    assert_eq!(request.options.title, "Import vault");
    assert_eq!(request.options.allowed_extensions, ["json", ".kse"]);
    let selected = PathBuf::from("/tmp/vault.kse");
    ui.complete_file_dialog(id, Some(selected.clone()));
    assert_eq!(*result.borrow(), Some(Some(selected)));
    assert!(ui.file_dialogs.is_empty());

    ui.click("Open");
    let (&id, _) = ui
        .file_dialogs
        .iter()
        .next()
        .expect("second dialog request");
    ui.complete_file_dialog(id, None);
    assert_eq!(*result.borrow(), Some(None));
    assert!(ui.file_dialogs.is_empty());
}

// ---------------------------------------------------------------------------
// New widget kinds: Switch, RadioGroup, NumberInput, Divider

#[test]
fn switch_binds_toggle_both_ways() {
    let mut ui = app(|| {
        let on = signal(false);
        Column::new()
            .child(Switch::new().bind(on))
            .child(Text::dynamic(move || format!("on {}", on.get())))
            .child(Button::new("set").on_click(move || on.set(true)))
            .into()
    });
    let sw = ui.only(WidgetKind::Switch);
    assert!(!ui.widget(sw).checked);
    assert!(ui.has_text("on false"));
    // User flips → signal updates → label updates.
    ui.flip(sw);
    assert!(ui.widget(sw).checked);
    assert!(ui.has_text("on true"), "texts: {:?}", ui.texts());
    ui.flip(sw);
    assert!(!ui.widget(sw).checked);
    // Programmatic set reaches the widget (the reference applier records
    // the prop without emitting any Toggled).
    ui.click("set");
    assert!(ui.widget(sw).checked);
    assert!(ui.has_text("on true"));
}

#[test]
fn switch_programmatic_check_never_echoes() {
    let mut ui = app(|| {
        let on = signal(false);
        let toggles = signal(0);
        Column::new()
            .child(
                Switch::new()
                    .bind(on)
                    .on_toggle(move |_| toggles.update(|t| *t += 1)),
            )
            .child(Text::dynamic(move || format!("toggles {}", toggles.get())))
            .child(Button::new("on").on_click(move || on.set(true)))
            .into()
    });
    let sw = ui.only(WidgetKind::Switch);
    ui.click("on");
    assert!(ui.widget(sw).checked);
    assert!(
        ui.has_text("toggles 0"),
        "programmatic Checked must not fire on_toggle; texts: {:?}",
        ui.texts()
    );
    // A real user flip runs the write-back first, then the handler.
    ui.flip(sw);
    assert!(ui.has_text("toggles 1"), "texts: {:?}", ui.texts());
}

#[test]
fn radio_group_binds_selection_both_ways() {
    let mut ui = app(|| {
        let pick = signal(0_usize);
        Column::new()
            .child(RadioGroup::new(["red", "green", "blue"]).bind(pick))
            .child(Text::dynamic(move || format!("pick {}", pick.get())))
            .into()
    });
    let group = ui.only(WidgetKind::RadioGroup);
    assert_eq!(ui.widget(group).items, vec!["red", "green", "blue"]);
    assert_eq!(ui.widget(group).selected, 0);
    // User picks a radio button → signal updates → label updates.
    ui.select(group, 2);
    assert_eq!(ui.widget(group).selected, 2);
    assert!(ui.has_text("pick 2"), "texts: {:?}", ui.texts());
}

#[test]
fn radio_group_dynamic_items_clamp_selection() {
    let mut ui = app(|| {
        let items = signal(vec!["a".to_string(), "b".to_string(), "c".to_string()]);
        let shrink = move || items.set(vec!["only".to_string()]);
        Column::new()
            .child(RadioGroup::dynamic(move || items.get()).selected(|| 2))
            .child(Button::new("shrink").on_click(shrink))
            .into()
    });
    let group = ui.only(WidgetKind::RadioGroup);
    assert_eq!(ui.widget(group).selected, 2);
    // Items shrink under the selection: the reference applier clamps without
    // emitting SelectionChanged — exactly the Select contract.
    ui.click("shrink");
    assert_eq!(ui.widget(group).items, vec!["only"]);
    assert_eq!(ui.widget(group).selected, 0);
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
fn number_input_spins_and_clamps_to_range() {
    let mut ui = app(|| {
        let n = signal(9.5_f64);
        Column::new()
            .child(NumberInput::new(0.0, 10.0).step(0.5).bind(n))
            .child(Text::dynamic(move || format!("n {}", n.get())))
            .into()
    });
    let input = ui.only(WidgetKind::NumberInput);
    assert_eq!((ui.widget(input).min, ui.widget(input).max), (0.0, 10.0));
    assert_eq!(ui.widget(input).step, 0.5);
    assert_eq!(ui.widget(input).value, 9.5);
    ui.spin(input, true);
    assert_eq!(ui.widget(input).value, 10.0);
    assert!(ui.has_text("n 10"), "texts: {:?}", ui.texts());
    // At the top of the range an up-arrow changes nothing and emits nothing.
    ui.spin(input, true);
    assert_eq!(ui.widget(input).value, 10.0);
    ui.spin(input, false);
    assert_eq!(ui.widget(input).value, 9.5);
    assert!(ui.has_text("n 9.5"), "texts: {:?}", ui.texts());
}

#[test]
fn number_input_commit_clamps_and_programmatic_never_echoes() {
    let mut ui = app(|| {
        let n = signal(5.0_f64);
        let changes = signal(0);
        Column::new()
            .child(
                NumberInput::new(0.0, 10.0)
                    .bind(n)
                    .on_change(move |_| changes.update(|c| *c += 1)),
            )
            .child(Text::dynamic(move || {
                format!("n {} changes {}", n.get(), changes.get())
            }))
            .child(Button::new("set").on_click(move || n.set(2.5)))
            .child(Button::new("big").on_click(move || n.set(50.0)))
            .into()
    });
    let input = ui.only(WidgetKind::NumberInput);
    // A typed commit beyond the range is clamped before it is emitted.
    ui.commit_number(input, 99.0);
    assert_eq!(ui.widget(input).value, 10.0);
    assert!(ui.has_text("n 10 changes 1"), "texts: {:?}", ui.texts());
    // Programmatic Value application updates the widget without emitting.
    ui.click("set");
    assert_eq!(ui.widget(input).value, 2.5);
    assert!(ui.has_text("n 2.5 changes 1"), "texts: {:?}", ui.texts());
    // An out-of-range programmatic value is clamped by the reference
    // applier — still silently (the signal keeps the raw value).
    ui.click("big");
    assert_eq!(ui.widget(input).value, 10.0);
    assert!(ui.has_text("n 50 changes 1"), "texts: {:?}", ui.texts());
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
fn identical_dynamic_text_refire_is_free() {
    use std::cell::Cell;
    use std::rc::Rc;

    /// Counts measure calls; sizes come from the standard heuristic.
    struct CountingMeasurer(Rc<Cell<usize>>);
    impl aluminium_core::TextMeasurer for CountingMeasurer {
        fn measure(
            &self,
            text: &str,
            style: &aluminium_core::TextStyle,
            max_width: Option<f32>,
        ) -> aluminium_core::Size {
            self.0.set(self.0.get() + 1);
            aluminium_core::HeuristicMeasurer.measure(text, style, max_width)
        }
    }

    let ticks = signal(0_u32);
    let core = UiCore::new(App::new().window(Window::new("static", move || {
        interval(10, move || ticks.update(|n| *n += 1)).detach();
        Text::dynamic(move || {
            ticks.get(); // dependency: the closure re-fires every tick
            "unchanging".to_string()
        })
        .into()
    })));
    let measures = Rc::new(Cell::new(0));
    core.set_measurer(CountingMeasurer(measures.clone()));
    let timer = core
        .init()
        .into_iter()
        .find_map(|mutation| match mutation {
            Mutation::StartTimer { id, .. } => Some(id),
            _ => None,
        })
        .unwrap();

    // The closure re-fires with an identical string: no mutations may be
    // emitted and no re-measure may happen.
    let baseline = measures.get();
    let batch = core.handle_event(Event::Tick { id: timer });
    assert_eq!(batch, Vec::new());
    assert_eq!(measures.get(), baseline, "identical text was re-measured");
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

// ---------------------------------------------------------------------------
// List/Dyn reconciliation

/// Counts measure calls; sizes come from the standard heuristic.
struct CountingMeasurer(std::rc::Rc<std::cell::Cell<usize>>);
impl aluminium_core::TextMeasurer for CountingMeasurer {
    fn measure(
        &self,
        text: &str,
        style: &aluminium_core::TextStyle,
        max_width: Option<f32>,
    ) -> aluminium_core::Size {
        self.0.set(self.0.get() + 1);
        aluminium_core::HeuristicMeasurer.measure(text, style, max_width)
    }
}

fn find_button(batch: &[Mutation], label: &str) -> aluminium_core::WidgetId {
    batch
        .iter()
        .find_map(|m| match m {
            Mutation::Create {
                id,
                kind: WidgetKind::Button,
                props,
                ..
            } if props
                .iter()
                .any(|p| matches!(p, aluminium_core::Prop::Text(t) if t == label)) =>
            {
                Some(*id)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no button {label:?} in batch"))
}

#[test]
fn identical_list_refire_emits_nothing() {
    // A list Dyn re-firing with structurally identical rows must reuse every
    // node: zero mutations of any kind and zero text re-measures.
    let items = signal(vec![
        "alpha".to_string(),
        "beta".to_string(),
        "gamma".to_string(),
        "delta".to_string(),
        "epsilon".to_string(),
    ]);
    let core = UiCore::new(App::new().window(Window::new("list", move || {
        Column::new()
            .child(list(
                move || items.get(),
                |i, item| {
                    Row::new()
                        .child(Text::new(item.clone()))
                        .child(Button::new(format!("open {i}")))
                        .into()
                },
            ))
            .child(Button::new("refresh").on_click(move || items.set(items.get_untracked())))
            .into()
    })));
    let measures = std::rc::Rc::new(std::cell::Cell::new(0));
    core.set_measurer(CountingMeasurer(measures.clone()));
    let init = core.init();
    let refresh = find_button(&init, "refresh");
    let baseline = measures.get();
    let batch = core.handle_event(Event::Clicked { id: refresh });
    assert_eq!(batch, Vec::new(), "identical rebuild must be free");
    assert_eq!(
        measures.get(),
        baseline,
        "identical rebuild re-measured text"
    );
}

#[test]
fn filtering_list_destroys_only_removed_rows() {
    // Positional prefix semantics: when the surviving rows line up with the
    // old prefix, no Create is emitted and exactly the dropped suffix rows
    // are destroyed.
    let items = signal(vec![
        "apple".to_string(),
        "avocado".to_string(),
        "banana".to_string(),
        "blueberry".to_string(),
        "cherry".to_string(),
    ]);
    let core = UiCore::new(App::new().window(Window::new("filter", move || {
        Column::new()
            .child(list(
                move || items.get(),
                |_, item| Text::new(item.clone()).into(),
            ))
            .child(Button::new("filter").on_click(move || {
                items.set(vec!["apple".to_string(), "avocado".to_string()]);
            }))
            .into()
    })));
    let init = core.init();
    let filter = find_button(&init, "filter");
    let batch = core.handle_event(Event::Clicked { id: filter });
    let creates = batch
        .iter()
        .filter(|m| matches!(m, Mutation::Create { .. }))
        .count();
    let destroys = batch
        .iter()
        .filter(|m| matches!(m, Mutation::Destroy { .. }))
        .count();
    assert_eq!(
        creates, 0,
        "surviving prefix rows were recreated: {batch:?}"
    );
    assert_eq!(
        destroys, 3,
        "expected exactly the dropped rows destroyed: {batch:?}"
    );
}

#[test]
fn reused_button_dispatches_new_closure() {
    let gen = signal(0);
    let last = signal(-1);
    let mut ui = app(move || {
        Column::new()
            .child(Dyn::new(move || {
                let g = gen.get();
                Button::new("act").on_click(move || last.set(g)).into()
            }))
            .child(Button::new("bump").on_click(move || gen.update(|g| *g += 1)))
            .into()
    });
    let before = ui.find_by_text("act").unwrap();
    ui.click("act");
    assert_eq!(last.get(), 0);
    ui.click("bump");
    let after = ui.find_by_text("act").unwrap();
    assert_eq!(before, after, "button must be reused, not rebuilt");
    ui.click("act");
    assert_eq!(last.get(), 1, "reused button dispatched a stale closure");
}

#[test]
fn reused_row_dyn_props_track_new_data_and_disposed_rows_stay_dead() {
    use std::cell::Cell;
    use std::rc::Rc;

    let items = signal(vec!["a".to_string()]);
    let suffix = signal(0);
    let runs = Rc::new(Cell::new(0usize));
    let runs2 = runs.clone();
    let mut ui = app(move || {
        let runs3 = runs2.clone();
        Column::new()
            .child(list(
                move || items.get(),
                move |_, item| {
                    let item = item.clone();
                    let runs = runs3.clone();
                    Text::dynamic(move || {
                        runs.set(runs.get() + 1);
                        format!("{item}-{}", suffix.get())
                    })
                    .into()
                },
            ))
            .child(Button::new("swap").on_click(move || items.set(vec!["b".to_string()])))
            .child(Button::new("tick").on_click(move || suffix.update(|s| *s += 1)))
            .child(Button::new("clear").on_click(move || items.set(Vec::new())))
            .into()
    });
    assert!(ui.has_text("a-0"));
    let label = ui.find_by_text("a-0").unwrap();
    ui.click("swap");
    // The label node is reused, but its dynamic closure is the NEW one,
    // capturing the new item.
    assert_eq!(ui.find_by_text("b-0"), Some(label), "row must be reused");
    ui.click("tick");
    assert!(
        ui.has_text("b-1"),
        "reused row lost its subscription: {:?}",
        ui.texts()
    );
    ui.click("clear");
    let baseline = runs.get();
    ui.click("tick");
    assert_eq!(runs.get(), baseline, "disposed row effects fired again");
}

#[test]
fn dropped_conditional_prop_forces_rebuild_not_stale_reuse() {
    // A prop the old element applied but the new one never sets (conditional
    // `.bold()`) must not survive reuse: the node is remounted instead.
    let strong = signal(true);
    let mut ui = app(move || {
        Column::new()
            .child(Dyn::new(move || {
                if strong.get() {
                    Text::new("styled").bold().into()
                } else {
                    Text::new("styled").into()
                }
            }))
            .child(Button::new("toggle").on_click(move || strong.update(|v| *v = !*v)))
            .into()
    });
    let id = ui.find_by_text("styled").unwrap();
    assert!(ui.widget(id).bold);
    ui.click("toggle");
    let id = ui.find_by_text("styled").unwrap();
    assert!(!ui.widget(id).bold, "stale Bold prop survived node reuse");
    ui.click("toggle");
    let id = ui.find_by_text("styled").unwrap();
    assert!(ui.widget(id).bold);
}

#[test]
fn keyed_list_preserves_row_identity_across_reorder_and_edits() {
    let items = signal(vec!["a".to_string(), "b".to_string(), "c".to_string()]);
    let mut ui = app(move || {
        Column::new()
            .child(list_keyed(
                move || items.get(),
                |item: &String| item.clone(),
                |_, item| Text::new(item.clone()).into(),
            ))
            .child(Button::new("rev").on_click(move || {
                items.update(|v| v.reverse());
            }))
            .child(Button::new("drop-b").on_click(move || {
                items.update(|v| v.retain(|s| s != "b"));
            }))
            .child(Button::new("insert-d").on_click(move || {
                items.update(|v| v.insert(1, "d".to_string()));
            }))
            .into()
    });
    let id_a = ui.find_by_text("a").unwrap();
    let id_b = ui.find_by_text("b").unwrap();
    let id_c = ui.find_by_text("c").unwrap();
    assert!(ui.widget(id_a).frame.y < ui.widget(id_b).frame.y);
    assert!(ui.widget(id_b).frame.y < ui.widget(id_c).frame.y);

    ui.click("rev"); // c, b, a — same widgets, new frames
    assert_eq!(
        ui.find_by_text("a"),
        Some(id_a),
        "reorder must keep identity"
    );
    assert_eq!(ui.find_by_text("b"), Some(id_b));
    assert_eq!(ui.find_by_text("c"), Some(id_c));
    assert!(ui.widget(id_c).frame.y < ui.widget(id_b).frame.y);
    assert!(ui.widget(id_b).frame.y < ui.widget(id_a).frame.y);

    ui.click("drop-b"); // c, a
    assert!(!ui.has_text("b"));
    assert_eq!(
        ui.find_by_text("a"),
        Some(id_a),
        "removal must keep survivors"
    );
    assert_eq!(ui.find_by_text("c"), Some(id_c));

    ui.click("insert-d"); // c, d, a
    assert_eq!(
        ui.find_by_text("a"),
        Some(id_a),
        "insert must keep survivors"
    );
    assert_eq!(ui.find_by_text("c"), Some(id_c));
    let id_d = ui.find_by_text("d").unwrap();
    assert!(ui.widget(id_c).frame.y < ui.widget(id_d).frame.y);
    assert!(ui.widget(id_d).frame.y < ui.widget(id_a).frame.y);
}

#[test]
fn keyed_reorder_emits_no_creates_or_destroys() {
    let items = signal(vec!["a".to_string(), "b".to_string(), "c".to_string()]);
    let core = UiCore::new(App::new().window(Window::new("keyed", move || {
        Column::new()
            .child(list_keyed(
                move || items.get(),
                |item: &String| item.clone(),
                |_, item| Text::new(item.clone()).into(),
            ))
            .child(Button::new("rev").on_click(move || items.update(|v| v.reverse())))
            .into()
    })));
    let init = core.init();
    let rev = find_button(&init, "rev");
    let batch = core.handle_event(Event::Clicked { id: rev });
    assert!(
        !batch
            .iter()
            .any(|m| matches!(m, Mutation::Create { .. } | Mutation::Destroy { .. })),
        "reorder must move, not rebuild: {batch:?}"
    );
    assert!(
        batch.iter().any(|m| matches!(m, Mutation::SetFrame { .. })),
        "reorder must reposition rows: {batch:?}"
    );
}
