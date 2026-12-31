//! The `Surface` kind as a button and with a menu: against the Rust
//! builder, and that a listener which comes or goes later changes nothing.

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

fn told_too_late() -> usize {
    host::LATE_LISTENERS.with(|n| n.replace(0))
}

/// A listener that comes or goes once it is shown builds nothing again: a
/// button stays one, which reports to whoever listens, and a plain surface
/// stays plain.
#[test]
fn it_is_a_button_or_not_from_when_it_is_first_shown() {
    for button in [false, true] {
        let mut ui = client(&card(button));
        let surface = ui.only(WidgetKind::Surface);
        let entry = ui.only(WidgetKind::TextInput);
        ui.type_text(entry, "typed");
        ui.focus(entry);
        let _ = told_too_late();
        let role = match button {
            true => AccessibilityRole::Button,
            false => AccessibilityRole::Group,
        };
        let shown = tree(&ui);
        for round in 0..3 {
            for (mask, listens) in [(EventMask::NONE, false), (EventMask::INVOKED, true)] {
                let at = format!("button: {button}, round {round}, listens: {listens}");
                let sent = apply_and_take(&mut ui, &[listen(1, mask)]);
                assert!(sent.is_empty(), "{at}: {sent:?}");
                // A build for another reason does not make it another thing.
                apply(&mut ui, prop(1, "cornerRadius", Value::Number(4.0)));
                apply(&mut ui, prop(1, "cornerRadius", Value::Null));
                assert_eq!(ui.only(WidgetKind::Surface), surface, "{at}");
                assert_eq!(ui.focused(), Some(entry), "{at}");
                assert_eq!(tree(&ui), shown, "{at}");
                let w = ui.widget(surface);
                assert_eq!((w.clickable, w.focusable), (button, button), "{at}");
                assert_eq!(w.role(), role, "{at}");
                assert!(w.a11y_label.is_none(), "{at}: the platform names it");
                ui.click_id(surface);
                assert_eq!(invoked(&ui), usize::from(button && listens), "{at}");
                let told = usize::from(!button && listens);
                assert_eq!(told_too_late(), told, "{at}");
            }
        }
    }
}

/// Until the batch that shows it is sent its listeners count, in any order:
/// before it is in a window, and after, in the same batch.
#[test]
fn a_listener_counts_until_the_surface_is_shown() {
    let on = || listen(1, EventMask::INVOKED);
    let off = || listen(1, EventMask::NONE);
    let put = || slot(100, "children", 1);
    for (batches, button) in [
        (vec![vec![on()], vec![put()]], true),
        (vec![vec![on()], vec![off()], vec![put()]], false),
        (vec![vec![put(), on()]], true),
        (vec![vec![on(), put(), off()]], false),
        (vec![vec![put()], vec![on()]], false),
    ] {
        let mut ui = client(&[create(100, "VStack"), open(100)]);
        let _ = told_too_late();
        apply(&mut ui, create(1, "Surface"));
        let late = batches == [vec![put()], vec![on()]];
        for ops in &batches {
            ui.core().apply_ops(ops).unwrap();
            ui.flush();
        }
        let role = match button {
            true => AccessibilityRole::Button,
            false => AccessibilityRole::Group,
        };
        let surface = ui.only(WidgetKind::Surface);
        assert_eq!(ui.widget(surface).role(), role, "{batches:?}");
        assert_eq!(told_too_late(), usize::from(late), "{batches:?}");
    }
}

/// How often Return, pressed in the window's grid, is reported.
fn typed(ui: &mut HeadlessUi) -> usize {
    let grid = ui.only(WidgetKind::CellGrid);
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
}

/// A window with a grid (1) in `mode`, whose client listens or not.
fn grid(mode: &str, listens: bool) -> HeadlessUi {
    let mut ops = vec![create(1, "CellGrid"), prop(1, "mode", text(mode))];
    if listens {
        ops.push(listen(1, EventMask::CELLS));
    }
    ops.extend([create(100, "VStack"), slot(100, "children", 1), open(100)]);
    let ui = client(&ops);
    let _ = told_too_late();
    ui
}

/// `auto` goes by the listener there was when the grid was shown, in
/// whichever mode it was shown.
#[test]
fn a_grid_switched_to_auto_goes_by_the_listener_it_was_shown_with() {
    for mode in ["readOnly", "interactive"] {
        for first in [false, true] {
            let mut ui = grid(mode, first);
            let at = format!("{mode}, first: {first}");
            // The other way round, then to `auto`, then listening.
            let other = match first {
                true => EventMask::NONE,
                false => EventMask::CELLS,
            };
            apply(&mut ui, listen(1, other));
            assert_eq!(told_too_late(), 0, "{at}: `mode` does not go by it");
            apply(&mut ui, prop(1, "mode", text("auto")));
            apply(&mut ui, listen(1, EventMask::CELLS));
            assert_eq!(typed(&mut ui), usize::from(first), "{at}");
        }
    }
}

/// The warning is about the mode the grid has now.
#[test]
fn a_late_listener_is_told_so_only_while_the_mode_goes_by_it() {
    let mut ui = grid("auto", false);
    for (mode, told, takes_keys) in [
        ("interactive", 0, true),
        ("auto", 1, false),
        ("readOnly", 0, false),
        ("auto", 1, false),
    ] {
        apply(&mut ui, prop(1, "mode", text(mode)));
        apply(&mut ui, listen(1, EventMask::NONE));
        apply(&mut ui, listen(1, EventMask::CELLS));
        assert_eq!(told_too_late(), told, "{mode}");
        assert_eq!(typed(&mut ui), usize::from(takes_keys), "{mode}");
    }
}

/// A grid whose `mode` is `auto` takes keys if the client listens when it is
/// first shown; an `interactive` one reports them to whoever listens.
#[test]
fn a_cell_grid_takes_keys_or_not_from_when_it_is_first_shown() {
    for (mode, first, takes_keys) in [
        ("auto", false, false),
        ("auto", true, true),
        ("interactive", false, true),
        ("readOnly", true, false),
    ] {
        let mut ui = grid(mode, first);
        let shown = ui.only(WidgetKind::CellGrid);
        for listens in [first, true, false, true] {
            let mask = match listens {
                true => EventMask::CELLS,
                false => EventMask::NONE,
            };
            let at = format!("{mode}, first: {first}, listens: {listens}");
            let sent = apply_and_take(&mut ui, &[listen(1, mask)]);
            assert!(sent.is_empty(), "{at}: {sent:?}");
            assert_eq!(ui.only(WidgetKind::CellGrid), shown);
            assert_eq!(typed(&mut ui), usize::from(takes_keys && listens), "{at}");
            let told = usize::from(mode == "auto" && !first && listens);
            assert_eq!(told_too_late(), told, "{at}");
        }
    }
}

/// What views read of the platform is there before an ops client's first
/// batch is built, and is the same once the core starts: a widget built in
/// between hears of the changes.
#[test]
fn the_platforms_signals_are_there_before_the_first_batch() {
    use crate::view::chrome::insets_signal;
    use crate::view::presentation::environment_signal;
    let core = crate::UiCore::new(crate::App::new());
    let signals = |core: &crate::UiCore| {
        let mut inner = core.inner.borrow_mut();
        (environment_signal(&mut *inner), insets_signal(&mut *inner))
    };
    core.set_capabilities(crate::headless::headless_capabilities());
    core.apply_ops(&[create(1, "DatePicker")]).unwrap();
    let before = signals(&core);
    assert!(before.0.is_some() && before.1.is_some());
    core.init();
    assert!(before == signals(&core), "the same ones");
}

/// A client's size of a grid wins over its filling, and it fills again when the
/// size goes: along the column or the row that the grid is in, whatever the node
/// between them.
#[test]
fn a_clients_grid_fills_only_where_it_has_no_size() {
    for row in [false, true] {
        let mut ui = client(&in_a_line(row, vec![create(1, "CellGrid")]));
        let size = |ui: &HeadlessUi| {
            let frame = ui.widget(ui.only(WidgetKind::CellGrid)).frame;
            if row {
                (frame.width, frame.height)
            } else {
                (frame.height, frame.width)
            }
        };
        // Along the line, and across it.
        let (filled, across) = size(&ui);
        assert!(filled > 150.0, "{filled}");
        let along = |points: f32, grow: f32| {
            let mut style = Style::default();
            let field = match row {
                true => &mut style.width,
                false => &mut style.height,
            };
            *field = Dim::Px(points);
            style.flex_grow = grow;
            style
        };
        for (style, expected) in [
            (along(120.0, 0.0), 120.0),
            (Style::default(), filled),
            (along(130.0, 0.0), 130.0),
            (along(120.0, 1.0), filled),
        ] {
            ui.core().apply_ops(&[restyle(1, &style)]).unwrap();
            ui.flush();
            assert_eq!(size(&ui), (expected, across), "in a row: {row}, {style:?}");
        }
    }
}

/// What a client says of any view that fills its space: a grow factor wins, 0
/// too, then a size, and taken back the view fills again. A size across the line
/// has no say in it.
#[test]
fn a_clients_grow_factor_wins_over_its_size_and_the_size_over_filling() {
    let composite = |name: &str| {
        let spec = registry().iter().find(|s| s.name == name).unwrap();
        filled(spec)
    };
    let mut scroll = vec![primitive(1, NodeKind::Scroll)];
    scroll.extend(label(10, "a line"));
    scroll.push(insert(1, 10));
    let mut views = vec![("Scroll", scroll)];
    for name in [
        "List",
        "Table",
        "WebView",
        "LogView",
        "SplitView",
        "NavigationSplit",
        "CellGrid",
    ] {
        views.push((name, composite(name)));
    }
    for (name, node) in views {
        for row in [false, true] {
            let mut ui = client(&in_a_line(row, node.clone()));
            // Said nothing, without a `SetStyle` too.
            let filled = length_of(&ui, row);
            assert!(filled > 200.0, "{name} in a row {row}: {filled}");
            let said = |along: Option<f32>, across: Option<f32>, grow: Option<f32>| {
                let dim = |size: Option<f32>| size.map_or(Dim::Auto, Dim::Px);
                let (width, height) = if row {
                    (along, across)
                } else {
                    (across, along)
                };
                let mut style = Style {
                    width: dim(width),
                    height: dim(height),
                    ..Style::default()
                };
                style.say_grow(grow);
                style
            };
            let nothing = said(None, None, None);
            let mut now = |style: &Style| {
                ui.core().apply_ops(&[restyle(1, style)]).unwrap();
                ui.flush();
                length_of(&ui, row)
            };
            for (style, expected) in [
                (said(Some(120.0), None, None), 120.0),
                (nothing.clone(), filled),
                (said(Some(120.0), None, Some(1.0)), filled),
                (said(Some(120.0), None, Some(0.0)), 120.0),
                (nothing.clone(), filled),
                (said(None, Some(90.0), None), filled),
            ] {
                assert_eq!(now(&style), expected, "{name} in a row {row}: {style:?}");
            }
            let its_own = now(&said(None, None, Some(0.0)));
            assert!(its_own < filled, "{name} in a row {row}: {its_own}");
            assert_eq!(now(&nothing), filled, "{name} in a row {row}, taken back");
        }
    }
}

/// A client's scroll view fills with a margin of the theme too, which is laid out
/// again when the theme changes.
#[test]
fn a_clients_scroll_view_with_a_tokens_margin_fills() {
    let mut style = Style::default();
    style.set_margin(crate::theme::Length::from(Space::Group).into());
    let mut node = vec![primitive(1, NodeKind::Scroll)];
    node.extend(label(10, "a line"));
    node.push(insert(1, 10));
    let mut ui = client(&in_a_line(false, node));
    let filled = length_of(&ui, false);
    ui.core().apply_ops(&[restyle(1, &style)]).unwrap();
    ui.flush();
    // The margin is within what it takes.
    assert_eq!(length_of(&ui, false), filled);
    let theme = app_theme(kit_spec());
    ui.core().apply_ops(&[theme]).unwrap();
    ui.flush();
    assert!(length_of(&ui, false) > 200.0);
}

/// The TypeScript package has the root of a window fill it, whatever height it
/// says, and so has to know which kinds fill by default: its list is what the
/// core does. That each then fills as the root is in `fills.test.mjs`.
#[test]
fn the_typescript_package_knows_every_kind_that_fills() {
    let of = |spec: &CompositeSpec, edit: fn(&mut Style)| {
        let mut style = Style::default();
        edit(&mut style);
        let ui = styled_line(false, &ThemeSpec::System, filled(spec), Some(&style));
        length_of(&ui, false)
    };
    let mut fill: Vec<&str> = (registry().iter())
        .filter(|spec| spec.outer_layout)
        .filter(|spec| {
            let unsaid = of(spec, |_| {});
            // One that always grows does so with a height too.
            unsaid > of(spec, |s| s.say_grow(Some(0.0)))
                && of(spec, |s| s.height = Dim::Px(120.0)) < unsaid
        })
        .map(|spec| spec.name)
        .collect();
    fill.sort_unstable();

    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../packages/aluminium-ts/index.js"
    );
    let source = std::fs::read_to_string(path).unwrap();
    let list = source.split_once("const FILLING = {").unwrap().1;
    let list = list.split_once("};").unwrap().0;
    let mut known: Vec<&str> = (list.split(']'))
        .filter_map(|entry| Some(entry.split_once(':')?.0.trim_matches([' ', ','])))
        .collect();
    known.sort_unstable();
    assert_eq!(known, fill, "FILLING in packages/aluminium-ts/index.js");
}
