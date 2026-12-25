//! The `Surface` kind as a button and with a menu: against the Rust
//! builder, and as the client's listener comes and goes.

use super::*;
use crate::protocol::{AccessibilityRole, Key, Modifiers, WidgetId};

const W: WindowId = WindowId(1);

fn listen(id: u64, events: EventMask) -> Op {
    Op::Listen {
        id: NodeId(id),
        events,
    }
}

fn token(name: &str) -> Value {
    Value::Color(ColorSpec::Token(name.into()))
}

/// A surface (1) with a text (2) and an entry (3), in a stack with a button.
fn card(listens: bool) -> Vec<Op> {
    let mut ops = vec![
        create(1, "Surface"),
        prop(1, "background", token("ControlBackground")),
        prop(1, "hoverBackground", token("FillHover")),
        create(2, "Text"),
        prop(2, "text", text("Report")),
        create(3, "TextInput"),
        slot(1, "children", 2),
        slot(1, "children", 3),
        create(10, "Button"),
        prop(10, "label", text("Other")),
        create(100, "VStack"),
        slot(100, "children", 1),
        slot(100, "children", 10),
        open(100),
    ];
    if listens {
        ops.push(listen(1, EventMask::INVOKED));
    }
    ops
}

fn invoked(ui: &HeadlessUi) -> usize {
    let events = ui.core().take_app_events();
    let ours = |e: &&AppEvent| {
        matches!(
            e,
            AppEvent::Node {
                id: NodeId(1),
                kind: NodeEventKind::Invoked,
                ..
            }
        )
    };
    events.iter().filter(ours).count()
}

fn apply(ui: &mut HeadlessUi, op: Op) {
    ui.core().apply_ops(&[op]).unwrap();
    ui.flush();
}

/// Everything the headless backend knows of the surface and its content.
fn tree(ui: &HeadlessUi) -> String {
    format!("{}{}", dump(ui), ui.a11y_tree())
}

#[test]
fn a_surface_with_a_listener_is_the_rust_builders_button() {
    for theme in [ThemeSpec::System, kit_spec()] {
        let ui = client(
            &[
                vec![app_theme(theme.clone())],
                vec![
                    create(1, "Surface"),
                    prop(1, "role", text("None")),
                    prop(1, "background", token("ControlBackground")),
                    prop(1, "hoverBackground", token("FillHover")),
                    prop(1, "align", text("Center")),
                    prop(1, "justify", text("Center")),
                    prop(
                        1,
                        "padding",
                        Value::Length(LengthSpec::Space("Md".into(), 1.0)),
                    ),
                    create(2, "Text"),
                    prop(2, "text", text("Open")),
                    slot(1, "children", 2),
                    listen(1, EventMask::INVOKED),
                    create(100, "VStack"),
                    slot(100, "children", 1),
                    open(100),
                ],
            ]
            .concat(),
        );
        let platform = crate::metrics::PlatformMetrics::platform(&crate::metrics::DefaultMetrics);
        let app = match theme {
            ThemeSpec::System => App::new(),
            _ => App::new().theme(kit().build_for(platform)),
        };
        let rust = || -> View {
            VStack::new()
                .child(
                    Surface::new()
                        .background(ColorToken::ControlBackground)
                        .align(Align::Center)
                        .justify(Justify::Center)
                        .padding(Space::Md)
                        .a11y_label("Open")
                        .on_hover(|_| {})
                        .on_click(|| {})
                        .child(Text::new("Open")),
                )
                .into()
        };
        let mut builder =
            HeadlessUi::new(app.window(Window::new("Settings", rust).size(480.0, 360.0)));
        builder.flush();
        assert_eq!(tree(&ui), tree(&builder), "{theme:?}");
        let (a, b) = (
            ui.only(WidgetKind::Surface),
            builder.only(WidgetKind::Surface),
        );
        let input = |ui: &HeadlessUi, id| {
            let w = ui.widget(id);
            (w.clickable, w.focusable, w.enabled, w.role())
        };
        assert_eq!(input(&ui, a), input(&builder, b), "{theme:?}");
        assert_eq!(ui.widget(a).role(), AccessibilityRole::Button);
    }
}

/// Space presses it everywhere, and Return where the platform's focused
/// button takes it: as a Rust surface with `on_click`.
#[test]
fn a_click_space_and_return_press_it_as_they_press_a_rust_surface() {
    let mut ui = client(&card(true));
    let surface = ui.only(WidgetKind::Surface);
    ui.click_id(surface);
    assert_eq!(invoked(&ui), 1, "a click");
    ui.focus(surface);
    ui.press_key(W, Key::Space, Modifiers::NONE);
    assert_eq!(invoked(&ui), 1, "Space");

    let clicks = Rc::new(std::cell::Cell::new(0));
    let count = clicks.clone();
    let mut rust = HeadlessUi::new(App::new().window(Window::new("Settings", move || {
        let count = count.clone();
        Surface::new()
            .on_click(move || count.set(count.get() + 1))
            .child(Text::new("Report"))
            .into()
    })));
    let id = rust.only(WidgetKind::Surface);
    rust.focus(id);
    rust.press_key(W, Key::Enter, Modifiers::NONE);
    ui.press_key(W, Key::Enter, Modifiers::NONE);
    assert_eq!(invoked(&ui), clicks.get(), "Return");
}

/// The surface keeps its widget, what is in it and the text typed there
/// while the client starts and stops listening, with the focus on it.
#[test]
fn a_listener_that_comes_and_goes_keeps_the_widget() {
    let mut ui = client(&card(false));
    let surface = ui.only(WidgetKind::Surface);
    let entry = ui.only(WidgetKind::TextInput);
    ui.type_text(entry, "typed");
    let plain = tree(&ui);
    let state = |ui: &HeadlessUi| {
        let w = ui.widget(surface);
        (w.clickable, w.focusable, w.role())
    };
    let group = (false, false, AccessibilityRole::Group);
    assert_eq!(state(&ui), group);
    assert!(ui.widget(surface).a11y_label.is_none());

    for round in 0..2 {
        apply(&mut ui, listen(1, EventMask::INVOKED));
        assert_eq!(ui.only(WidgetKind::Surface), surface, "round {round}");
        assert_eq!(ui.only(WidgetKind::TextInput), entry, "round {round}");
        assert_eq!(state(&ui), (true, true, AccessibilityRole::Button));
        assert_eq!(ui.widget(surface).a11y_label.as_deref(), Some("Report"));
        ui.focus(surface);
        ui.hover(surface, true);
        ui.press_key(W, Key::Space, Modifiers::NONE);
        assert_eq!(invoked(&ui), 1, "round {round}");

        // Gone while it has the focus and the pointer.
        apply(&mut ui, listen(1, EventMask::NONE));
        assert_eq!(ui.only(WidgetKind::Surface), surface, "round {round}");
        assert_eq!(state(&ui), group, "round {round}");
        assert_eq!(tree(&ui), plain, "round {round}: no hover, no name");
        ui.press_key(W, Key::Space, Modifiers::NONE);
        ui.click_id(surface);
        assert_eq!(invoked(&ui), 0, "round {round}");
        assert_eq!(ui.widget(entry).text, "typed");
    }
}

#[test]
fn a_disabled_one_is_a_button_that_cannot_be_pressed() {
    let mut ui = client(&card(true));
    let surface = ui.only(WidgetKind::Surface);
    let rest = tree(&ui);
    let fill = ui.widget(surface).background;
    ui.hover(surface, true);
    ui.flush();
    let hovered = ui.widget(surface).background;
    assert_ne!(hovered, fill);

    only_patches(
        &apply_and_take(&mut ui, &[prop(1, "enabled", Value::Bool(false))]),
        "disabling it",
    );
    let w = ui.widget(surface);
    assert_eq!((w.enabled, w.focusable), (false, false));
    assert_eq!(w.role(), AccessibilityRole::Button);
    assert_eq!(w.background, fill, "a press would do nothing");
    ui.click_id(surface);
    assert_eq!(invoked(&ui), 0);

    only_patches(
        &apply_and_take(&mut ui, &[prop(1, "enabled", Value::Bool(true))]),
        "enabling it",
    );
    assert_eq!(
        ui.widget(surface).background,
        hovered,
        "the pointer is there"
    );
    ui.hover(surface, false);
    ui.flush();
    assert_eq!(tree(&ui), rest);
    ui.click_id(surface);
    assert_eq!(invoked(&ui), 1);
}

/// The name follows the texts in it, however deep; an `a11yLabel` wins.
#[test]
fn a_button_is_named_by_the_texts_in_it() {
    let mut ops = card(true);
    ops.extend([
        create(4, "HStack"),
        create(5, "Text"),
        prop(5, "text", text("12 pages")),
        create(6, "Text"),
        prop(6, "text", text("·")),
        Op::SetProp {
            id: NodeId(6),
            prop: Prop::AccessibilityHidden(true),
        },
        slot(4, "children", 5),
        slot(4, "children", 6),
        slot(1, "children", 4),
    ]);
    let mut ui = client(&ops);
    let surface = ui.only(WidgetKind::Surface);
    let name = |ui: &HeadlessUi| ui.widget(surface).a11y_label.clone();
    assert_eq!(name(&ui).as_deref(), Some("Report 12 pages"));
    apply(&mut ui, prop(2, "text", text("Notes")));
    assert_eq!(name(&ui).as_deref(), Some("Notes 12 pages"));
    apply(&mut ui, prop(5, "a11yLabel", text("twelve pages")));
    assert_eq!(name(&ui).as_deref(), Some("Notes twelve pages"));
    apply(&mut ui, Op::RemoveNode { id: NodeId(5) });
    assert_eq!(name(&ui).as_deref(), Some("Notes"));
    apply(&mut ui, prop(1, "a11yLabel", text("Open the notes")));
    assert_eq!(name(&ui).as_deref(), Some("Open the notes"));
    assert_eq!(ui.only(WidgetKind::Surface), surface);
}

/// Its fills are the theme's: at rest, under the pointer, and a role's own
/// where it has no `background`.
#[test]
fn its_colours_follow_a_theme_change() {
    use crate::protocol::SurfaceRole;
    let platform = crate::metrics::PlatformMetrics::platform(&crate::metrics::DefaultMetrics);
    // What a Rust surface of this role, or with this fill, shows.
    let rust = |kit: &DesignKit, role: Option<SurfaceRole>, fill: Option<ColorToken>| {
        let app = App::new().theme(kit.build_for(platform));
        let ui = HeadlessUi::new(app.window(Window::new("Settings", move || {
            let mut surface = Surface::new();
            if let Some(role) = role {
                surface = surface.role(role);
            }
            if let Some(fill) = fill {
                surface = surface.background(fill);
            }
            surface.into()
        })));
        ui.widget(ui.only(WidgetKind::Surface)).background
    };
    for (name, role) in [
        ("None", None),
        ("Group", Some(SurfaceRole::Group)),
        ("Card", Some(SurfaceRole::Card)),
    ] {
        let mut ops = card(true);
        ops.insert(1, prop(1, "role", text(name)));
        let fill = role.is_none().then_some(ColorToken::ControlBackground);
        if fill.is_none() {
            ops.retain(
                |op| !matches!(op, Op::SetCompositeProp { name, .. } if name == "background"),
            );
        }
        let mut ui = client(&ops);
        let surface = ui.only(WidgetKind::Surface);
        for kit in [kit(), DesignKit::graphite(), DesignKit::sorbet()] {
            apply(&mut ui, app_theme(ThemeSpec::Kit(Box::new(kit.clone()))));
            for over in [false, true, false] {
                ui.hover(surface, over);
                ui.flush();
                let wanted = match over {
                    true => rust(&kit, None, Some(ColorToken::FillHover)),
                    false => rust(&kit, role, fill),
                };
                assert_eq!(ui.widget(surface).background, wanted, "{name}, {over}");
            }
        }
    }
}

#[test]
fn a_surface_has_a_menu_as_long_as_the_client_gives_it_one() {
    let mut ui = client(&card(false));
    let surface: WidgetId = ui.only(WidgetKind::Surface);
    assert!(!ui.request_context_menu(surface, 1.0, 1.0));
    apply(&mut ui, rows::commands(vec![rows::command("copy", 5)]));
    apply(&mut ui, rows::menu_of(1, &["copy"]));
    assert_eq!(ui.only(WidgetKind::Surface), surface);
    assert!(ui.request_context_menu(surface, 1.0, 1.0));
    ui.choose_context_menu_item(&["copy"]).unwrap();
    let events = ui.core().take_app_events();
    let ran = |e: &AppEvent| matches!(e, AppEvent::Command { .. });
    assert_eq!(events.iter().filter(|e| ran(e)).count(), 1, "{events:?}");
    apply(&mut ui, rows::menu_of(1, &[]));
    assert_eq!(ui.only(WidgetKind::Surface), surface);
    assert!(!ui.request_context_menu(surface, 1.0, 1.0));
}

/// A grid whose `mode` is `auto` takes keys from when the client listens.
#[test]
fn a_cell_grid_takes_keys_once_the_client_listens() {
    let mut ui = client(&[
        create(1, "CellGrid"),
        create(100, "VStack"),
        slot(100, "children", 1),
        open(100),
    ]);
    let grid = ui.only(WidgetKind::CellGrid);
    let typed = |ui: &mut HeadlessUi| {
        ui.focus(grid);
        ui.press_key(W, Key::Enter, Modifiers::NONE);
        let events = ui.core().take_app_events();
        let input = |e: &&AppEvent| {
            matches!(
                e,
                AppEvent::Node {
                    kind: NodeEventKind::CellInput(crate::protocol::CellInput::Key { .. }),
                    ..
                }
            )
        };
        events.iter().filter(input).count()
    };
    assert_eq!(typed(&mut ui), 0);
    apply(&mut ui, listen(1, EventMask::CELLS));
    assert_eq!(ui.only(WidgetKind::CellGrid), grid);
    assert_eq!(typed(&mut ui), 1);
}
