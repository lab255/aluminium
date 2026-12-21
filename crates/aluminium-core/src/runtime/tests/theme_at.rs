//! `UiCore::theme_at`: the theme a backend draws a menu in.

use crate::headless::{headless_capabilities, HeadlessUi};
use crate::protocol::{Appearance, ColorValue, Environment, Event, Rgba, WidgetId, WindowId};
use crate::reactive::{live_counts, signal};
use crate::theme::{ColorToken, Theme, ThemePlace, ThemeScope, ThemeSource};
use crate::tree::composite::{ThemePreset, ThemeSpec, ThemeTarget};
use crate::tree::{NodeId, NodeKind, Op, WindowOptions};
use crate::view::{Button, Column, Dyn, Menu, MenuItem, Surface, View};
use crate::{App, UiCore, Window};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const W: WindowId = WindowId(1);

fn accent(n: u8) -> Theme {
    Theme::aluminium().with_color(ColorToken::Accent, Rgba::rgb(n, n, n))
}

/// The accent (one of [`accent`]'s) at `place`.
fn at(ui: &HeadlessUi, place: ThemePlace) -> u8 {
    let theme = ui.core().theme_at(place).expect("a theme");
    match theme.resolve(ColorToken::Accent) {
        ColorValue::Rgba(c) => c.r,
        other => panic!("{other:?}"),
    }
}

fn menu() -> Menu {
    Menu::new("").item(MenuItem::new("Item", || {}))
}

fn surface(id: &'static str) -> Surface {
    Surface::new().test_id(id).context_menu(menu)
}

fn widget(ui: &HeadlessUi, id: &str) -> ThemePlace {
    ThemePlace::Widget(ui.find_by_test_id(id).expect("the widget"))
}

/// A widget's place is the innermost `ThemeScope` around it, though the
/// child is built before the scope exists, and after a rebuild too.
#[test]
fn a_widgets_theme_is_the_scope_around_it() {
    let version = signal(0);
    let app = App::new()
        .theme(accent(1))
        .window(Window::new("w", move || {
            Column::new()
                .child(surface("plain"))
                .child(ThemeScope::new(
                    accent(2),
                    Column::new()
                        .child(surface("scoped"))
                        .child(ThemeScope::new(accent(3), surface("inner")))
                        .child(Dyn::new(move || {
                            version.get();
                            View::from(surface("rebuilt"))
                        })),
                ))
                .into()
        }));
    let mut ui = HeadlessUi::new(app);
    for round in 0..2 {
        assert_eq!(at(&ui, widget(&ui, "plain")), 1);
        assert_eq!(at(&ui, widget(&ui, "scoped")), 2);
        assert_eq!(at(&ui, widget(&ui, "inner")), 3);
        assert_eq!(at(&ui, widget(&ui, "rebuilt")), 2, "round {round}");
        assert_eq!(at(&ui, ThemePlace::Window(W)), 1);
        assert_eq!(at(&ui, ThemePlace::App), 1);
        version.set(round + 1);
        ui.flush();
    }
}

/// A snapshot does not follow the theme; asking again shows the new one,
/// the window's appearance and the platform's contrast.
#[test]
fn a_snapshot_stays_and_the_next_one_is_current() {
    let theme = signal(accent(1));
    let app = App::new()
        .theme(theme)
        .window(Window::new("w", || surface("s").into()));
    let mut ui = HeadlessUi::new(app);
    let place = widget(&ui, "s");
    let first = ui.core().theme_at(place).unwrap();
    assert_eq!(ui.core().theme_at(place).unwrap(), first);
    theme.set(accent(9));
    ui.flush();
    assert_eq!(at(&ui, place), 9);
    assert_eq!(
        first.resolve(ColorToken::Accent),
        ColorValue::Rgba(Rgba::rgb(1, 1, 1))
    );
    ui.core().handle_event(Event::WindowAppearanceChanged {
        window: W,
        appearance: Appearance::Dark,
    });
    let dark = ui.core().theme_at(place).unwrap();
    assert_eq!(dark.appearance(), Appearance::Dark);
    assert_ne!(dark.menu().background, first.menu().background);
    assert!(!dark.high_contrast());
    let environment = Environment {
        increase_contrast: true,
        ..Environment::default()
    };
    ui.core()
        .handle_event(Event::EnvironmentChanged(environment));
    let high = ui.core().theme_at(place).unwrap();
    assert!(high.high_contrast());
    assert_ne!(high.menu(), dark.menu());
    // The app has no window: the backend says which appearance it is in.
    let app = ui.core().theme_at(ThemePlace::App).unwrap();
    assert_eq!(app.appearance(), Appearance::Light);
    assert_eq!(app.in_appearance(Appearance::Dark).menu(), high.menu());
}

/// An app without a theme has the platform's, everywhere.
#[test]
fn without_a_theme_every_place_has_the_platforms() {
    let ui = HeadlessUi::new(App::new().window(Window::new("w", || surface("s").into())));
    let names = [widget(&ui, "s"), ThemePlace::Window(W), ThemePlace::App]
        .map(|p| ui.core().theme_at(p).unwrap().theme().name.to_string());
    assert_eq!(names, ["System", "System", "System"]);
}

/// Asked while a click is being handled, and while the menu's own builder
/// runs, as a backend painting from inside a dispatch does.
#[test]
fn it_answers_while_an_event_is_dispatched() {
    let core: Rc<RefCell<Option<UiCore>>> = Rc::default();
    let seen: Rc<RefCell<Vec<Option<Appearance>>>> = Rc::default();
    let ask = {
        let (core, seen) = (core.clone(), seen.clone());
        move || {
            if let Some(core) = &*core.borrow() {
                let theme = core.theme_at(ThemePlace::Window(W));
                seen.borrow_mut().push(theme.map(|t| t.appearance()));
            }
        }
    };
    let app = App::new().window(Window::new("w", move || {
        let (click, build) = (ask.clone(), ask.clone());
        Button::new("Go")
            .test_id("go")
            .on_click(click)
            .context_menu(move || {
                build();
                menu()
            })
            .into()
    }));
    let mut ui = HeadlessUi::new(app);
    *core.borrow_mut() = Some(ui.core().clone());
    let go = ui.find_by_test_id("go").unwrap();
    ui.click("Go");
    assert!(ui.request_context_menu(go, 0.0, 0.0));
    assert_eq!(*seen.borrow(), [Some(Appearance::Light); 2]);
    core.borrow_mut().take();
}

/// Nothing is left behind by asking, whatever the theme computes, and
/// nothing subscribes: an effect that asks does not run again.
#[test]
fn asking_leaves_no_reactive_state() {
    let shade = signal(4u8);
    let theme = ThemeSource::computed(move || {
        // App code may create state while computing.
        let made = signal(shade.get());
        crate::reactive::effect(move || {
            made.get();
        });
        accent(made.get())
    });
    let app = App::new()
        .theme(theme)
        .window(Window::new("w", || surface("s").into()));
    let ui = HeadlessUi::new(app);
    let places = [widget(&ui, "s"), ThemePlace::Window(W), ThemePlace::App];
    let before = live_counts();
    for _ in 0..50 {
        for place in places {
            assert_eq!(at(&ui, place), 4);
        }
    }
    assert_eq!(live_counts(), before, "(signals, effects, scopes)");
    let runs = Rc::new(Cell::new(0));
    let (core, count) = (ui.core().clone(), runs.clone());
    let (scope, ()) = crate::reactive::create_scope(|| {
        crate::reactive::effect(move || {
            count.set(count.get() + 1);
            core.theme_at(ThemePlace::Window(W));
        });
    });
    shade.set(5);
    assert_eq!(runs.get(), 1);
    crate::reactive::dispose_scope(scope);
    assert_eq!(at(&ui, ThemePlace::App), 5);
}

/// What is gone has no theme, and a panic in the app's theme is kept, not
/// unwound into the backend.
#[test]
fn a_place_that_is_gone_or_a_panicking_theme_has_none() {
    let shown = signal(true);
    let broken = signal(false);
    let theme = ThemeSource::computed(move || {
        assert!(!crate::reactive::untrack(|| broken.get()), "broken theme");
        accent(1)
    });
    let app = App::new().theme(theme).window(Window::new("w", move || {
        Dyn::new(move || {
            if shown.get() {
                View::from(surface("s"))
            } else {
                View::from(Column::new())
            }
        })
        .into()
    }));
    let mut ui = HeadlessUi::new(app);
    let place = widget(&ui, "s");
    shown.set(false);
    ui.flush();
    assert!(ui.core().theme_at(place).is_none());
    for place in [
        ThemePlace::Widget(WidgetId(9999)),
        ThemePlace::Window(WindowId(9)),
    ] {
        assert!(ui.core().theme_at(place).is_none());
    }
    let counts = live_counts();
    broken.set(true);
    assert!(ui.core().theme_at(ThemePlace::Window(W)).is_none());
    assert!(ui.core().theme_at(ThemePlace::App).is_none());
    assert_eq!(live_counts(), counts, "the panic left nothing behind");
    let panic = ui.core().take_panic().expect("kept");
    assert!(panic.contains("broken theme"), "{panic}");
    broken.set(false);
    assert!(ui.core().theme_at(ThemePlace::App).is_some());
}

/// An ops client's themes: a node's reaches the widgets inside it, then
/// the window's, then the app's.
#[test]
fn an_ops_clients_themes_are_found_by_node_window_and_app() {
    const ROOT: NodeId = NodeId(1);
    let node = |id, kind| Op::CreateNode { id, kind };
    let child = |parent, child| Op::InsertChild {
        parent,
        child,
        before: None,
    };
    let core = UiCore::new(App::new().name("Ops"));
    core.apply_ops(&[
        node(ROOT, NodeKind::Column),
        node(NodeId(2), NodeKind::Column),
        node(NodeId(3), NodeKind::Surface),
        node(NodeId(4), NodeKind::Surface),
        child(ROOT, NodeId(2)),
        child(NodeId(2), NodeId(3)),
        child(ROOT, NodeId(4)),
        Op::OpenWindow {
            window: W,
            options: WindowOptions::new("Ops"),
            root: ROOT,
        },
    ])
    .expect("the window opens");
    let mut ui = HeadlessUi::from_core(core, headless_capabilities());
    let batch = ui.core().init();
    ui.apply_mutations(batch);
    let place = |ui: &HeadlessUi, id| {
        ThemePlace::Widget(ui.core().inner.borrow().tree.widget(NodeId(id)).unwrap())
    };
    let names = |ui: &HeadlessUi| {
        [
            place(ui, 3),
            place(ui, 4),
            ThemePlace::Window(W),
            ThemePlace::App,
        ]
        .map(|p| ui.core().theme_at(p).unwrap().theme().name.to_string())
    };
    assert_eq!(names(&ui), ["System"; 4]);
    for (target, preset, want) in [
        (
            ThemeTarget::App,
            ThemePreset::Aluminium,
            ["Aluminium", "Aluminium", "Aluminium", "Aluminium"],
        ),
        (
            ThemeTarget::Window(W),
            ThemePreset::Fluent,
            ["Fluent", "Fluent", "Fluent", "Aluminium"],
        ),
        (
            ThemeTarget::Node(NodeId(2)),
            ThemePreset::Adwaita,
            ["Adwaita", "Fluent", "Fluent", "Aluminium"],
        ),
    ] {
        ui.core()
            .apply_ops(&[Op::SetTheme {
                target,
                theme: ThemeSpec::Preset(preset),
            }])
            .expect("the theme applies");
        ui.flush();
        assert_eq!(names(&ui), want);
    }
}
