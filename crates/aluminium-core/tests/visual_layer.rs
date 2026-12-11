//! End-to-end core tests: views → mutations → fake native tree → events.
//! These exercise exactly the protocol a real backend sees, with contract
//! validation on every batch.
//!
//! Visual layer: surfaces, secure input, appearance, timers, symbol images and file dialogs.

mod common;
use common::*;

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

#[test]
fn headless_records_effective_text_and_window_background_colours() {
    use aluminium_core::SystemColor;

    let dark = aluminium_core::signal(false);
    let mut ui = HeadlessUi::new(
        App::new()
            .window(
                Window::new("solid", move || {
                    Column::new()
                        .child(Text::new("fixed").color(Rgba::rgb(9, 8, 7)))
                        .child(Text::new("plain"))
                        .child(Button::new("darken").on_click(move || dark.set(true)))
                        .child(Text::new("dynamic").dynamic_color(move || {
                            if dark.get() {
                                Rgba::rgb(255, 255, 255)
                            } else {
                                Rgba::rgb(0, 0, 0)
                            }
                        }))
                        .into()
                })
                .background(WindowBackground::Solid(SystemColor::Accent.into())),
            )
            .window(
                Window::new("rgba", || Text::new("x").into())
                    .background(WindowBackground::Solid(Rgba::new(1, 2, 3, 4).into())),
            ),
    );

    let colour_of = |ui: &HeadlessUi, text: &str| {
        ui.widgets
            .values()
            .find(|w| w.text == text)
            .unwrap_or_else(|| panic!("no widget {text:?}"))
            .text_color
    };
    assert_eq!(colour_of(&ui, "fixed"), Some(Rgba::rgb(9, 8, 7)));
    assert_eq!(colour_of(&ui, "plain"), None, "no colour is the default");
    assert_eq!(colour_of(&ui, "dynamic"), Some(Rgba::rgb(0, 0, 0)));
    ui.click("darken");
    assert_eq!(colour_of(&ui, "dynamic"), Some(Rgba::rgb(255, 255, 255)));

    // System colours are recorded as the colour the backend would paint.
    assert_eq!(
        ui.windows[&WindowId(1)].background,
        WindowBackground::Solid(SystemColor::Accent.placeholder_rgba().into())
    );
    assert_eq!(
        ui.windows[&WindowId(2)].background,
        WindowBackground::Solid(Rgba::new(1, 2, 3, 4).into())
    );
}

#[test]
fn legacy_appearance_broadcast_skips_closed_windows() {
    let first = signal(Appearance::Light);
    let second = signal(Appearance::Light);
    let core = UiCore::new(
        App::new()
            .window(Window::new("first", move || {
                let appearance = use_appearance();
                effect(move || first.set(appearance()));
                Text::new("first").into()
            }))
            .window(Window::new("second", move || {
                let appearance = use_appearance();
                effect(move || second.set(appearance()));
                Text::new("second").into()
            })),
    );
    let _ = core.init();
    let closed = core.handle_event(Event::WindowCloseRequested {
        window: WindowId(1),
    });
    assert!(closed
        .iter()
        .any(|m| matches!(m, Mutation::CloseWindow { window } if *window == WindowId(1))));

    // The process-wide event must not write the closed window's disposed
    // appearance signal; the surviving window still updates.
    let _ = core.handle_event(Event::AppearanceChanged(Appearance::Dark));
    assert_eq!(second.get(), Appearance::Dark);
    assert_eq!(first.get(), Appearance::Light, "closed window is untouched");
}
