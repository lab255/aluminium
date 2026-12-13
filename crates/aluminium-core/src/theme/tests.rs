//! Theme engine tests: token resolution, presets, and how theme and
//! appearance changes reach widgets (headless, through the real runtime).

use super::*;
use crate::headless::HeadlessUi;
use crate::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics};
use crate::protocol::{
    ControlSize, Event, FontFamily, HeuristicMeasurer, Mutation, Rgba, SystemColor, WidgetId,
    WidgetKind, WindowBackground, WindowId,
};
use crate::reactive::signal;
use crate::view::{list_keyed, Button, Column, Divider, Dyn, Image, Row, Surface, Text};
use crate::{UiCore, Window};

const RED: Rgba = Rgba::rgb(220, 0, 0);
const BLUE: Rgba = Rgba::rgb(0, 0, 220);
const WINDOW: WindowId = WindowId(1);

fn light(theme: &Theme, token: ColorToken) -> ColorValue {
    theme.resolve(token, Appearance::Light)
}

fn dark(theme: &Theme, token: ColorToken) -> ColorValue {
    theme.resolve(token, Appearance::Dark)
}

/// A `UiCore` driven directly, so tests see the raw mutation batches.
fn core(app: App) -> (UiCore, Vec<Mutation>) {
    let core = UiCore::new(app);
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    (core, init)
}

/// The id of the widget created with `Prop::Text(text)`.
fn created(batch: &[Mutation], text: &str) -> WidgetId {
    batch
        .iter()
        .find_map(|m| match m {
            Mutation::Create { id, props, .. }
                if props
                    .iter()
                    .any(|p| matches!(p, Prop::Text(t) if t == text)) =>
            {
                Some(*id)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no widget created with text {text:?}"))
}

/// The id of the only widget of `kind` created in `batch`.
fn created_kind(batch: &[Mutation], kind: WidgetKind) -> WidgetId {
    let ids: Vec<_> = batch
        .iter()
        .filter_map(|m| match m {
            Mutation::Create { id, kind: k, .. } if *k == kind => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(ids.len(), 1, "expected one {kind:?}");
    ids[0]
}

/// The props `id` was created with.
fn create_props(batch: &[Mutation], id: WidgetId) -> Vec<Prop> {
    batch
        .iter()
        .find_map(|m| match m {
            Mutation::Create { id: i, props, .. } if *i == id => Some(props.clone()),
            _ => None,
        })
        .expect("widget created")
}

/// Every `SetProp` for `id` in `batch`.
fn set_props(batch: &[Mutation], id: WidgetId) -> Vec<Prop> {
    batch
        .iter()
        .filter_map(|m| match m {
            Mutation::SetProp { id: i, prop } if *i == id => Some(prop.clone()),
            _ => None,
        })
        .collect()
}

fn assert_only_set_props(batch: &[Mutation]) {
    assert!(!batch.is_empty(), "expected SetProp mutations");
    for m in batch {
        assert!(
            matches!(m, Mutation::SetProp { .. }),
            "only SetProp expected, got {m:?} in {batch:#?}"
        );
    }
}

// ---------------------------------------------------------------------------
// Acceptance: switching the app theme patches widgets with SetProp only.

#[test]
fn switching_the_app_theme_changes_token_colours_through_set_prop_only() {
    let theme = signal(Theme::aluminium());
    let (core, init) = core(
        App::new()
            .window(Window::new("t", move || {
                Column::new()
                    .child(Text::new("label").color(ColorToken::Label))
                    .child(
                        Surface::new()
                            .background(ColorToken::ControlBackground)
                            .border_color(ColorToken::Separator)
                            .child(Text::new("inside")),
                    )
                    .child(Image::symbol("star").tint(ColorToken::Accent))
                    .child(Text::new("fixed").color(Rgba::rgb(1, 2, 3)))
                    .child(Text::new("dynamic").dynamic_color(|| ColorToken::Danger))
                    .child(
                        Button::new("switch")
                            .control_style(ControlStyle::Native)
                            .on_click(move || theme.set(Theme::system())),
                    )
                    .into()
            }))
            .theme(theme),
    );
    let aluminium = Theme::aluminium();
    let label = created(&init, "label");
    let surface = created_kind(&init, WidgetKind::Surface);
    let image = created_kind(&init, WidgetKind::Image);
    let fixed = created(&init, "fixed");
    let dynamic = created(&init, "dynamic");
    // Tokens resolve on mount and arrive in the Create, not as a later
    // SetProp.
    assert!(create_props(&init, label)
        .contains(&Prop::TextColor(Some(light(&aluminium, ColorToken::Label)))));
    assert!(
        create_props(&init, surface).contains(&Prop::Background(light(
            &aluminium,
            ColorToken::ControlBackground
        )))
    );
    assert!(
        create_props(&init, dynamic).contains(&Prop::TextColor(Some(light(
            &aluminium,
            ColorToken::Danger
        ))))
    );

    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "switch"),
    });
    assert_only_set_props(&batch);
    let system = Theme::macos();
    assert_eq!(
        set_props(&batch, label),
        [Prop::TextColor(Some(SystemColor::Label.into()))]
    );
    assert_eq!(
        set_props(&batch, surface),
        [
            Prop::Background(SystemColor::ControlBackground.into()),
            Prop::BorderColor(SystemColor::Separator.into()),
        ]
    );
    assert_eq!(
        set_props(&batch, image),
        [Prop::ImageTint(SystemColor::Accent.into())]
    );
    assert_eq!(
        set_props(&batch, dynamic),
        [Prop::TextColor(Some(light(&system, ColorToken::Danger)))]
    );
    assert!(
        set_props(&batch, fixed).is_empty(),
        "a fixed colour is not themed"
    );

    // Switching to an equal theme costs nothing.
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "switch"),
    });
    assert_eq!(batch, Vec::new());
}

// ---------------------------------------------------------------------------
// Acceptance: an appearance flip re-resolves adaptive and token colours.

#[test]
fn flipping_window_appearance_re_resolves_adaptive_and_token_colours() {
    let (core, init) = core(
        App::new()
            .window(Window::new("t", || {
                Column::new()
                    .child(Text::new("adaptive").color(Color::adaptive(RED, BLUE)))
                    .child(Text::new("token").color(ColorToken::Label))
                    .child(Surface::new().background(ColorToken::WindowBackground))
                    .child(Text::new("system").color(SystemColor::SecondaryLabel))
                    .into()
            }))
            .theme(Theme::aluminium()),
    );
    let theme = Theme::aluminium();
    let adaptive = created(&init, "adaptive");
    let token = created(&init, "token");
    let surface = created_kind(&init, WidgetKind::Surface);
    let system = created(&init, "system");
    assert!(create_props(&init, adaptive).contains(&Prop::TextColor(Some(RED.into()))));

    let batch = core.handle_event(Event::WindowAppearanceChanged {
        window: WINDOW,
        appearance: Appearance::Dark,
    });
    assert_only_set_props(&batch);
    assert_eq!(
        set_props(&batch, adaptive),
        [Prop::TextColor(Some(BLUE.into()))]
    );
    assert_eq!(
        set_props(&batch, token),
        [Prop::TextColor(Some(dark(&theme, ColorToken::Label)))]
    );
    assert_eq!(
        set_props(&batch, surface),
        [Prop::Background(dark(&theme, ColorToken::WindowBackground))]
    );
    assert!(
        set_props(&batch, system).is_empty(),
        "the backend resolves system colours itself"
    );

    let batch = core.handle_event(Event::WindowAppearanceChanged {
        window: WINDOW,
        appearance: Appearance::Light,
    });
    assert_eq!(
        set_props(&batch, token),
        [Prop::TextColor(Some(light(&theme, ColorToken::Label)))]
    );
    assert_eq!(
        set_props(&batch, adaptive),
        [Prop::TextColor(Some(RED.into()))]
    );
}

#[test]
fn system_theme_tokens_pass_through_and_ignore_appearance_flips() {
    // No App::theme: the fallback is Theme::system().
    let (core, init) = core(App::new().window(Window::new("t", || {
        Column::new()
            .child(Text::new("token").color(ColorToken::SecondaryLabel))
            .child(Text::new("status").color(ColorToken::Danger))
            .into()
    })));
    let token = created(&init, "token");
    let status = created(&init, "status");
    assert!(create_props(&init, token)
        .contains(&Prop::TextColor(Some(SystemColor::SecondaryLabel.into()))));
    let batch = core.handle_event(Event::WindowAppearanceChanged {
        window: WINDOW,
        appearance: Appearance::Dark,
    });
    assert_only_set_props(&batch);
    assert!(set_props(&batch, token).is_empty());
    // Danger has no system colour yet, so it is an adaptive pair.
    assert_eq!(
        set_props(&batch, status),
        [Prop::TextColor(Some(dark(
            &Theme::macos(),
            ColorToken::Danger
        )))]
    );
}

// ---------------------------------------------------------------------------
// Acceptance: ThemeScope overrides tokens in its subtree, including inside a
// Dyn after a rebuild.

#[test]
fn theme_scope_overrides_tokens_in_its_subtree_including_dyn_rebuilds() {
    const PINK: Rgba = Rgba::rgb(200, 30, 90);
    const GREEN: Rgba = Rgba::rgb(1, 160, 2);
    let n = signal(0);
    let app_theme = signal(Theme::aluminium());
    let mut ui = HeadlessUi::new(
        App::new()
            .window(Window::new("t", move || {
                Column::new()
                    .child(Text::new("outside").color(ColorToken::Accent))
                    .child(ThemeScope::modify(
                        |t| t.colors.accent = PINK.into(),
                        Column::new()
                            .child(Text::new("inside").color(ColorToken::Accent))
                            .child(Text::new("inside label").color(ColorToken::Label))
                            .child(Dyn::new(move || {
                                Column::new()
                                    .child(
                                        Text::new(format!("dyn {}", n.get()))
                                            .color(ColorToken::Accent),
                                    )
                                    .child(
                                        Text::new(format!("dyn label {}", n.get()))
                                            .color(ColorToken::Label),
                                    )
                                    .into()
                            })),
                    ))
                    // A scope that is itself rebuilt by a Dyn.
                    .child(Dyn::new(move || {
                        ThemeScope::new(
                            Theme::aluminium().with_color(ColorToken::Accent, GREEN),
                            Text::new(format!("scoped {}", n.get())).color(ColorToken::Accent),
                        )
                        .into()
                    }))
                    .child(
                        Button::new("bump")
                            .control_style(ControlStyle::Native)
                            .on_click(move || n.update(|v| *v += 1)),
                    )
                    .child(
                        Button::new("system")
                            .control_style(ControlStyle::Native)
                            .on_click(move || app_theme.set(Theme::system())),
                    )
                    .into()
            }))
            .theme(app_theme),
    );
    let color = |ui: &HeadlessUi, text: &str| {
        let id = ui
            .find_by_text(text)
            .unwrap_or_else(|| panic!("no {text:?}"));
        ui.widget(id).text_color
    };
    let aluminium = Theme::aluminium();
    let accent = light(&aluminium, ColorToken::Accent).placeholder_rgba();
    assert_eq!(color(&ui, "outside"), Some(accent));
    assert_eq!(color(&ui, "inside"), Some(PINK));
    assert_eq!(color(&ui, "dyn 0"), Some(PINK));
    assert_eq!(color(&ui, "scoped 0"), Some(GREEN));

    ui.click("bump");
    assert_eq!(color(&ui, "dyn 1"), Some(PINK), "after a Dyn rebuild");
    assert_eq!(color(&ui, "scoped 1"), Some(GREEN), "a rebuilt scope");
    assert_eq!(color(&ui, "outside"), Some(accent));

    // The modified scope follows its parent: a dark flip changes the
    // inherited label but not the overridden accent.
    ui.set_appearance(Appearance::Dark);
    let dark_label = Some(dark(&aluminium, ColorToken::Label).placeholder_rgba());
    assert_eq!(color(&ui, "inside label"), dark_label);
    assert_eq!(
        color(&ui, "dyn label 1"),
        dark_label,
        "a prop mounted by a Dyn rebuild still follows the scope's theme"
    );
    assert_eq!(color(&ui, "inside"), Some(PINK));
    assert_eq!(
        color(&ui, "outside"),
        Some(dark(&aluminium, ColorToken::Accent).placeholder_rgba())
    );

    // So does switching the app theme underneath it.
    ui.click("system");
    assert_eq!(
        color(&ui, "inside label"),
        Some(SystemColor::Label.placeholder_rgba())
    );
    assert_eq!(color(&ui, "inside"), Some(PINK));
    assert_eq!(color(&ui, "dyn 1"), Some(PINK));
    assert_eq!(
        color(&ui, "dyn label 1"),
        Some(SystemColor::Label.placeholder_rgba())
    );
    assert_eq!(
        color(&ui, "scoped 1"),
        Some(GREEN),
        "a replaced theme ignores the app's"
    );
    assert_eq!(
        color(&ui, "outside"),
        Some(SystemColor::Accent.placeholder_rgba())
    );
}

#[test]
fn theme_scope_with_its_own_signal_switches_only_its_subtree() {
    let scoped = signal(Theme::aluminium());
    let (core, init) = core(App::new().window(Window::new("t", move || {
        Column::new()
            .child(Text::new("outside").color(ColorToken::Label))
            .child(ThemeScope::new(
                scoped,
                Text::new("inside").color(ColorToken::Label),
            ))
            .child(
                Button::new("go")
                    .control_style(ControlStyle::Native)
                    .on_click(move || scoped.set(Theme::system())),
            )
            .into()
    })));
    let inside = created(&init, "inside");
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "go"),
    });
    assert_eq!(
        batch,
        vec![Mutation::SetProp {
            id: inside,
            prop: Prop::TextColor(Some(SystemColor::Label.into())),
        }]
    );
}

#[test]
fn theme_scope_does_not_change_layout() {
    // A scope adds no layout node: percentage sizes, a divider's stretch and
    // growth all resolve against the real parent, wrapped or not.
    fn frames(scoped: bool) -> Vec<(f32, f32, f32, f32)> {
        let view = move || -> View {
            let wrap = |v: View| -> View {
                if scoped {
                    ThemeScope::new(Theme::aluminium(), v).into()
                } else {
                    v
                }
            };
            Column::new()
                .child(Text::new("top"))
                .child(wrap(Text::new("grows").grow().into()))
                .child(
                    Row::new()
                        .width(400.0)
                        .child(wrap(Text::new("half").width_percent(50.0).into())),
                )
                .child(Row::new().height(80.0).child(Text::new("left")).child(wrap(
                    Divider::new().control_style(ControlStyle::Native).into(),
                )))
                .child(wrap(
                    Dyn::new(|| Text::new("rebuilt").width_percent(25.0).into()).into(),
                ))
                .child(Text::new("bottom"))
                .into()
        };
        let ui = HeadlessUi::new(App::new().window(Window::new("t", view).size(400.0, 400.0)));
        let mut ids: Vec<_> = ["top", "grows", "half", "left", "rebuilt", "bottom"]
            .iter()
            .map(|t| ui.find_by_text(t).unwrap())
            .collect();
        ids.push(ui.only(WidgetKind::Divider));
        ids.iter()
            .map(|id| {
                let f = ui.widget(*id).frame;
                (f.x, f.y, f.width, f.height)
            })
            .collect()
    }
    let plain = frames(false);
    assert_eq!(plain[2].2, 200.0, "half of the 400pt row");
    assert_eq!(plain[6].3, 80.0, "the divider spans the row's height");
    assert_eq!(frames(true), plain);
}

#[test]
fn build_time_reads_see_the_scope_when_built_inside_it() {
    let ui = HeadlessUi::new(
        App::new()
            .window(Window::new("t", || {
                Column::new()
                    .child(Text::new(format!("app {:?}", use_control_style())))
                    .child(ThemeScope::control_style(
                        ControlStyle::Themed,
                        // Built before the scope is mounted: sees the app's.
                        Text::new(format!("eager {:?}", use_control_style())),
                    ))
                    .child(ThemeScope::modify_with(
                        |t| t.control_style = ControlStyle::Themed,
                        || Text::new(format!("lazy {:?}", use_control_style())),
                    ))
                    .child(ThemeScope::new_with(Theme::aluminium(), || {
                        Text::new(format!("named {}", use_theme().get().name))
                    }))
                    .into()
            }))
            .theme(Theme::macos().with_control_style(ControlStyle::Native)),
    );
    for text in [
        "app Native",
        "eager Native",
        "lazy Themed",
        "named Aluminium",
    ] {
        assert!(ui.has_text(text), "missing {text:?} in {:?}", ui.texts());
    }
}

#[test]
fn a_dynamic_colour_tracks_appearance_even_if_it_starts_fixed() {
    let adaptive = signal(false);
    let (core, init) = core(App::new().window(Window::new("t", move || {
        let pick = move || -> Color {
            if adaptive.get() {
                Color::adaptive(RED, BLUE)
            } else {
                RED.into()
            }
        };
        Column::new()
            .child(Text::new("text").dynamic_color(pick))
            .child(Surface::new().dynamic_background(pick))
            .child(
                Button::new("go")
                    .control_style(ControlStyle::Native)
                    .on_click(move || adaptive.set(true)),
            )
            .into()
    })));
    let text = created(&init, "text");
    let surface = created_kind(&init, WidgetKind::Surface);
    let batch = core.handle_event(Event::WindowAppearanceChanged {
        window: WINDOW,
        appearance: Appearance::Dark,
    });
    assert_eq!(batch, Vec::new(), "a fixed colour ignores the flip");
    // The switch runs during an event, outside any window: the appearance
    // must have been captured at mount.
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "go"),
    });
    assert_eq!(
        set_props(&batch, text),
        [Prop::TextColor(Some(BLUE.into()))]
    );
    assert_eq!(set_props(&batch, surface), [Prop::Background(BLUE.into())]);
    let batch = core.handle_event(Event::WindowAppearanceChanged {
        window: WINDOW,
        appearance: Appearance::Light,
    });
    assert_eq!(set_props(&batch, text), [Prop::TextColor(Some(RED.into()))]);
}

#[test]
fn the_last_app_theme_call_wins() {
    let label = |name: &'static str| {
        Window::new(name, move || {
            Text::new(name).color(ColorToken::Label).into()
        })
    };
    let colour = |app: App, name: &str| {
        let (_core, init) = core(app);
        let props = create_props(&init, created(&init, name));
        props
            .into_iter()
            .find(|p| matches!(p, Prop::TextColor(_)))
            .expect("a text colour")
    };
    let system = Prop::TextColor(Some(SystemColor::Label.into()));
    let aluminium = Prop::TextColor(Some(light(&Theme::aluminium(), ColorToken::Label)));
    // After the window, twice: the last call wins.
    let app = || {
        App::new()
            .window(label("a"))
            .theme(Theme::aluminium())
            .theme(Theme::macos())
    };
    assert_eq!(colour(app(), "a"), system);
    let app = || {
        App::new()
            .window(label("a"))
            .theme(Theme::macos())
            .theme(Theme::aluminium())
    };
    assert_eq!(colour(app(), "a"), aluminium);
    // Before the window: the order relative to `.window()` does not matter.
    let app = || App::new().theme(Theme::aluminium()).window(label("a"));
    assert_eq!(colour(app(), "a"), aluminium);
    // Windows added before and after a call both read the last theme.
    let app = || {
        App::new()
            .theme(Theme::macos())
            .window(label("a"))
            .theme(Theme::aluminium())
            .window(label("b"))
    };
    assert_eq!(colour(app(), "a"), aluminium);
    assert_eq!(colour(app(), "b"), aluminium);
}

// ---------------------------------------------------------------------------
// One override order for builder setters: the last call wins.

/// The value the backend ends up with for `kind`'s prop: the last one in
/// the create props, as the backend applies them in order.
fn effective(props: &[Prop], kind: &Prop) -> Prop {
    props
        .iter()
        .rev()
        .find(|p| std::mem::discriminant(*p) == std::mem::discriminant(kind))
        .cloned()
        .unwrap_or_else(|| panic!("no {kind:?} in {props:?}"))
}

#[test]
fn builder_setters_follow_one_order_the_last_call_wins() {
    let theme = signal(Theme::aluminium());
    let size = signal(40.0);
    let (core, init) = core(
        App::new()
            .window(Window::new("t", move || {
                Column::new()
                    .child(
                        Text::new("token then rgba")
                            .color(ColorToken::Accent)
                            .color(RED),
                    )
                    .child(
                        Text::new("rgba then token")
                            .color(RED)
                            .color(ColorToken::Accent),
                    )
                    .child(
                        Text::new("dynamic then rgba")
                            .dynamic_color(|| ColorToken::Accent)
                            .color(RED),
                    )
                    .child(
                        Text::new("rgba then dynamic")
                            .color(RED)
                            .dynamic_color(|| ColorToken::Accent),
                    )
                    .child(
                        Text::new("role then size")
                            .text_style(TextRole::Title1)
                            .font_size(30.0)
                            .font_family(FontFamily::Mono),
                    )
                    .child(
                        Text::new("size then role")
                            .font_size(9.0)
                            .bold()
                            .text_style(TextRole::Body),
                    )
                    .child(
                        Text::new("role then dynamic size")
                            .text_style(TextRole::Title1)
                            .dynamic_font_size(move || size.get()),
                    )
                    .child(
                        Surface::new()
                            .dynamic_background(|| ColorToken::Accent)
                            .background(BLUE),
                    )
                    .child(
                        Button::new("theme")
                            .control_style(ControlStyle::Native)
                            .on_click(move || theme.set(Theme::system())),
                    )
                    .child(
                        Button::new("size")
                            .control_style(ControlStyle::Native)
                            .on_click(move || size.set(50.0)),
                    )
                    .into()
            }))
            .theme(theme),
    );
    let accent = light(&Theme::aluminium(), ColorToken::Accent);
    let color = Prop::TextColor(None);
    let font = Prop::FontSize(0.0);
    let props = |text| create_props(&init, created(&init, text));
    assert_eq!(
        effective(&props("token then rgba"), &color),
        Prop::TextColor(Some(RED.into()))
    );
    assert_eq!(
        effective(&props("rgba then token"), &color),
        Prop::TextColor(Some(accent))
    );
    assert_eq!(
        effective(&props("dynamic then rgba"), &color),
        Prop::TextColor(Some(RED.into()))
    );
    assert_eq!(
        effective(&props("rgba then dynamic"), &color),
        Prop::TextColor(Some(accent))
    );
    let role = props("role then size");
    assert_eq!(effective(&role, &font), Prop::FontSize(30.0));
    assert_eq!(
        effective(&role, &Prop::FontFamily(FontFamily::System)),
        Prop::FontFamily(FontFamily::Mono)
    );
    assert_eq!(
        effective(&role, &Prop::Bold(false)),
        Prop::Bold(true),
        "Title1's weight"
    );
    let body = props("size then role");
    assert_eq!(effective(&body, &font), Prop::FontSize(14.0));
    assert_eq!(effective(&body, &Prop::Bold(false)), Prop::Bold(false));
    assert_eq!(
        effective(&props("role then dynamic size"), &font),
        Prop::FontSize(40.0)
    );
    let surface = created_kind(&init, WidgetKind::Surface);
    assert_eq!(
        effective(
            &create_props(&init, surface),
            &Prop::Background(BLUE.into())
        ),
        Prop::Background(BLUE.into())
    );

    // A theme switch re-runs the earlier, overridden setters; they must not
    // bring their values back.
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "theme"),
    });
    for text in ["token then rgba", "dynamic then rgba"] {
        assert_eq!(set_props(&batch, created(&init, text)), [], "{text}");
    }
    // The role's weight was not overridden, so only it follows the switch.
    for text in ["role then size", "role then dynamic size"] {
        assert_eq!(
            set_props(&batch, created(&init, text)),
            [Prop::Bold(false)],
            "{text}"
        );
    }
    assert_eq!(set_props(&batch, surface), []);
    let accent = Prop::TextColor(Some(SystemColor::Accent.into()));
    assert_eq!(
        set_props(&batch, created(&init, "rgba then token")),
        std::slice::from_ref(&accent)
    );
    assert_eq!(
        set_props(&batch, created(&init, "rgba then dynamic")),
        [accent]
    );
    // The role, not the earlier 9pt, follows the switch.
    assert!(!set_props(&batch, created(&init, "size then role")).contains(&Prop::FontSize(9.0)));

    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "size"),
    });
    assert_eq!(
        set_props(&batch, created(&init, "role then dynamic size")),
        [Prop::FontSize(50.0)]
    );
}

#[test]
fn overridden_setters_never_run_or_subscribe() {
    use std::cell::Cell;
    let loser = signal(1.0_f32);
    let winner = signal(20.0_f32);
    let loser_runs = Rc::new(Cell::new(0));
    let winner_runs = Rc::new(Cell::new(0));
    let (lr, wr) = (loser_runs.clone(), winner_runs.clone());
    let (core, init) = core(App::new().window(Window::new("t", move || {
        let (lr, lr2, lr3, wr) = (lr.clone(), lr.clone(), lr.clone(), wr.clone());
        Column::new()
            .child(
                Text::new("size")
                    .dynamic_font_size(move || {
                        lr.set(lr.get() + 1);
                        loser.get()
                    })
                    .text_style(TextRole::Title1)
                    .dynamic_font_size(move || {
                        wr.set(wr.get() + 1);
                        winner.get()
                    }),
            )
            .child(
                Text::new("color")
                    .dynamic_color(move || {
                        lr2.set(lr2.get() + 1);
                        if loser.get() > 1.0 {
                            RED
                        } else {
                            BLUE
                        }
                    })
                    .color(RED),
            )
            .child(
                Surface::new()
                    .dynamic_background(move || {
                        lr3.set(lr3.get() + 1);
                        if loser.get() > 1.0 {
                            RED
                        } else {
                            BLUE
                        }
                    })
                    .background(ColorToken::Accent),
            )
            .child(Button::new("loser").on_click(move || loser.set(2.0)))
            .child(Button::new("winner").on_click(move || winner.set(30.0)))
            .into()
    })));
    let size = created(&init, "size");
    assert_eq!(
        effective(&create_props(&init, size), &Prop::FontSize(0.0)),
        Prop::FontSize(20.0)
    );
    assert_eq!(
        (loser_runs.get(), winner_runs.get()),
        (0, 1),
        "each winner runs once at mount"
    );
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "loser"),
    });
    assert_eq!(
        batch,
        Vec::new(),
        "nothing subscribed to the loser's signal"
    );
    assert_eq!((loser_runs.get(), winner_runs.get()), (0, 1));
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "winner"),
    });
    assert_eq!(set_props(&batch, size), [Prop::FontSize(30.0)]);
    assert_eq!((loser_runs.get(), winner_runs.get()), (0, 2));
}

fn with_accent(color: Rgba) -> Theme {
    Theme::aluminium().with_color(ColorToken::Accent, color)
}

#[test]
fn a_nested_scope_follows_the_scope_around_it() {
    let outer = signal(with_accent(RED));
    let n = signal(0);
    let (core, init) = core(
        App::new()
            .window(Window::new("t", move || {
                Column::new()
                    .child(ThemeScope::new(
                        outer,
                        ThemeScope::modify_with(
                            |t| t.control_style = ControlStyle::Themed,
                            move || {
                                Column::new()
                                    .child(Text::new("static").color(ColorToken::Accent))
                                    .child(Dyn::new(move || {
                                        Text::new(format!("dyn {}", n.get()))
                                            .color(ColorToken::Accent)
                                            .into()
                                    }))
                                    .child(list_keyed(
                                        || vec![1],
                                        |i| *i,
                                        |_, i| {
                                            Text::new(format!("row {i}"))
                                                .color(ColorToken::Accent)
                                                .into()
                                        },
                                    ))
                            },
                        ),
                    ))
                    .child(Button::new("blue").on_click(move || outer.set(with_accent(BLUE))))
                    .child(Button::new("rebuild").on_click(move || n.set(1)))
                    .into()
            }))
            .theme(Theme::macos()),
    );
    let red = Prop::TextColor(Some(RED.into()));
    let blue = Prop::TextColor(Some(BLUE.into()));
    for text in ["static", "dyn 0", "row 1"] {
        assert!(
            create_props(&init, created(&init, text)).contains(&red),
            "{text}"
        );
    }
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "blue"),
    });
    for text in ["static", "dyn 0", "row 1"] {
        assert_eq!(
            set_props(&batch, created(&init, text)),
            std::slice::from_ref(&blue),
            "{text}"
        );
    }
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "rebuild"),
    });
    let rebuilt = batch.iter().find_map(|m| match m {
        Mutation::SetProp {
            prop: Prop::Text(t),
            ..
        } if t == "dyn 1" => Some(()),
        Mutation::Create { props, .. } if props.contains(&Prop::Text("dyn 1".into())) => Some(()),
        _ => None,
    });
    assert!(rebuilt.is_some(), "{batch:?}");
    assert!(
        !batch
            .iter()
            .any(|m| matches!(m, Mutation::SetProp { prop, .. } if *prop == red)),
        "the rebuilt label keeps the outer scope's blue: {batch:?}"
    );
}

#[test]
fn effects_built_in_a_scope_belong_to_it() {
    use std::cell::{Cell, RefCell};
    let tick = signal(0);
    let seen = Rc::new(RefCell::new(Vec::new()));
    let runs = Rc::new(Cell::new(0));
    // Built before anything is mounted, outside any reactive scope.
    let pane: View = {
        let (seen, runs) = (seen.clone(), runs.clone());
        ThemeScope::new_with(Theme::aluminium(), move || {
            crate::reactive::effect(move || {
                tick.get();
                runs.set(runs.get() + 1);
                seen.borrow_mut().push(use_theme().get().name.to_string());
            });
            Text::new("pane")
        })
        .into()
    };
    let pane = RefCell::new(Some(pane));
    let core = UiCore::new(
        App::new()
            .window(Window::new("pane", move || {
                pane.borrow_mut().take().expect("built once")
            }))
            .window(Window::new("other", || Text::new("other").into()))
            .theme(Theme::macos()),
    );
    core.set_measurer(HeuristicMeasurer);
    core.init();
    tick.set(1);
    // Re-runs resolve the theme from the scope the effect belongs to.
    assert_eq!(*seen.borrow(), ["Aluminium", "Aluminium"]);
    // ...and it is disposed with the window the scope is mounted in.
    core.handle_event(Event::WindowCloseRequested { window: WINDOW });
    let before = runs.get();
    tick.set(2);
    assert_eq!(runs.get(), before, "the effect died with its window");
}

#[test]
fn a_computed_theme_reads_the_theme_around_it() {
    let rename =
        |name: &'static str| ThemeSource::computed(move || use_theme().get().with_name(name));
    let ui = HeadlessUi::new(
        App::new()
            .window(Window::new("t", move || {
                Column::new()
                    .child(Text::new(format!("app {}", use_theme().get().name)))
                    .child(Text::new("app accent").color(ColorToken::Accent))
                    .child(ThemeScope::new_with(rename("Inner"), || {
                        Column::new()
                            .child(Text::new(format!("inner {}", use_theme().get().name)))
                            .child(Text::new("inner accent").color(ColorToken::Accent))
                    }))
                    .into()
            }))
            .theme(ThemeSource::computed(|| use_theme().get().with_name("App"))),
    );
    assert!(ui.has_text("app App"), "{:?}", ui.texts());
    assert!(ui.has_text("inner Inner"), "{:?}", ui.texts());
    // Both derive from the system theme around the app.
    let accent = Some(SystemColor::Accent.placeholder_rgba());
    for text in ["app accent", "inner accent"] {
        let id = ui.find_by_text(text).unwrap();
        assert_eq!(ui.widget(id).text_color, accent, "{text}");
    }
}

#[test]
fn a_scope_built_in_a_dyn_rebuilds_once_per_change() {
    use std::cell::Cell;
    let n = signal(0);
    let builds = Rc::new(Cell::new(0));
    let b = builds.clone();
    let (core, init) = core(
        App::new()
            .window(Window::new("t", move || {
                let b = b.clone();
                Column::new()
                    .child(Dyn::new(move || {
                        let count = n.get();
                        let b = b.clone();
                        ThemeScope::modify_with(
                            |_| {},
                            move || {
                                b.set(b.get() + 1);
                                Text::new(format!("{} {count}", use_theme().get().name))
                            },
                        )
                        .into()
                    }))
                    .child(
                        Button::new("go")
                            .control_style(ControlStyle::Native)
                            .on_click(move || n.set(n.get() + 1)),
                    )
                    .into()
            }))
            .theme(Theme::aluminium()),
    );
    created(&init, "Aluminium 0");
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "go"),
    });
    assert_eq!(builds.get(), 2, "one rebuild for one click");
    assert!(
        batch.contains(&Mutation::SetProp {
            id: created(&init, "Aluminium 0"),
            prop: Prop::Text("Aluminium 1".into()),
        }),
        "{batch:?}"
    );
}

#[test]
fn a_nested_scope_builds_against_the_scope_around_it() {
    let ui = HeadlessUi::new(
        App::new()
            .window(Window::new("t", || {
                ThemeScope::new(
                    Theme::aluminium().with_name("Outer"),
                    ThemeScope::modify_with(
                        |t| t.control_style = ControlStyle::Themed,
                        || {
                            let theme = use_theme().get();
                            Text::new(format!("{} {:?}", theme.name, theme.control_style))
                        },
                    ),
                )
                .into()
            }))
            .theme(Theme::macos()),
    );
    assert!(ui.has_text("Outer Themed"), "{:?}", ui.texts());
}

#[test]
fn a_scopes_effects_die_with_its_window_whatever_its_child() {
    use std::cell::{Cell, RefCell};
    for child in ["text input", "empty column"] {
        let tick = signal(0);
        let runs = Rc::new(Cell::new(0));
        let pane: View = {
            let runs = runs.clone();
            ThemeScope::new_with(Theme::aluminium(), move || -> View {
                crate::reactive::effect(move || {
                    tick.get();
                    runs.set(runs.get() + 1);
                });
                if child == "text input" {
                    crate::view::TextInput::new().into()
                } else {
                    Column::new().into()
                }
            })
            .into()
        };
        let pane = RefCell::new(Some(pane));
        let core = UiCore::new(
            App::new()
                .window(Window::new("pane", move || {
                    pane.borrow_mut().take().unwrap()
                }))
                .window(Window::new("other", || Text::new("other").into())),
        );
        core.set_measurer(HeuristicMeasurer);
        core.init();
        tick.set(1);
        assert_eq!(runs.get(), 2, "{child}: alive while mounted");
        core.handle_event(Event::WindowCloseRequested { window: WINDOW });
        tick.set(2);
        assert_eq!(runs.get(), 2, "{child}: disposed with its window");
    }
}

#[test]
fn reactive_visibility_inside_a_scope_reads_the_scope_theme() {
    let ui = HeadlessUi::new(
        App::new()
            .window(Window::new("t", || {
                Column::new()
                    .child(ThemeScope::new(
                        Theme::aluminium().with_name("Hide"),
                        Text::new("inside").hidden(|| use_theme().get().name == "Hide"),
                    ))
                    .child(Text::new("outside").hidden(|| use_theme().get().name == "Hide"))
                    .into()
            }))
            .theme(Theme::macos()),
    );
    assert!(ui.widget(ui.find_by_text("inside").unwrap()).hidden);
    assert!(!ui.widget(ui.find_by_text("outside").unwrap()).hidden);
}

#[test]
fn an_unchanged_rebuild_of_a_scoped_surface_emits_nothing() {
    let n = signal(0);
    let (core, init) = core(
        App::new()
            .window(Window::new("t", move || {
                Column::new()
                    .child(Dyn::new(move || {
                        n.get();
                        ThemeScope::new_with(Theme::aluminium(), || {
                            Surface::new()
                                .on_click(|| {})
                                .focusable(false)
                                .child(Text::new("surface"))
                        })
                        .into()
                    }))
                    .child(
                        Button::new("go")
                            .control_style(ControlStyle::Native)
                            .on_click(move || n.set(n.get() + 1)),
                    )
                    .into()
            }))
            .theme(Theme::macos()),
    );
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "go"),
    });
    assert_eq!(batch, Vec::new());
}

#[test]
fn a_computed_theme_follows_the_window_appearance() {
    let by_appearance = || {
        ThemeSource::computed(|| {
            let around = use_theme();
            let accent = if around.appearance() == Appearance::Dark {
                BLUE
            } else {
                RED
            };
            around.get().with_color(ColorToken::Accent, accent)
        })
    };
    let (core, init) = core(
        App::new()
            .window(Window::new("t", move || {
                Column::new()
                    .child(Text::new("app").color(ColorToken::Accent))
                    .child(ThemeScope::new(
                        by_appearance(),
                        Text::new("plain").color(ColorToken::Accent),
                    ))
                    .child(ThemeScope::modify(
                        |_| {},
                        ThemeScope::new(
                            by_appearance(),
                            Text::new("inner").color(ColorToken::Accent),
                        ),
                    ))
                    .child(ThemeScope::new(
                        by_appearance(),
                        ThemeScope::modify(|_| {}, Text::new("outer").color(ColorToken::Accent)),
                    ))
                    .into()
            }))
            .theme(by_appearance()),
    );
    let labels = ["app", "plain", "inner", "outer"];
    for text in labels {
        assert!(
            create_props(&init, created(&init, text)).contains(&Prop::TextColor(Some(RED.into())))
        );
    }
    for (appearance, color) in [(Appearance::Dark, BLUE), (Appearance::Light, RED)] {
        let batch = core.handle_event(Event::WindowAppearanceChanged {
            window: WINDOW,
            appearance,
        });
        for text in labels {
            assert_eq!(
                set_props(&batch, created(&init, text)),
                [Prop::TextColor(Some(color.into()))],
                "{text} in {appearance:?}"
            );
        }
    }
}

#[test]
fn a_fallback_remount_binds_each_reactive_prop_once() {
    use std::cell::Cell;
    let swap = signal(false);
    let text = signal("a");
    let runs = Rc::new(Cell::new(0));
    let r = runs.clone();
    let (core, init) = core(App::new().window(Window::new("t", move || {
        let r = r.clone();
        Column::new()
            .child(Dyn::new(move || {
                if swap.get() {
                    let r = r.clone();
                    ThemeScope::new(
                        Theme::aluminium(),
                        ThemeScope::modify(
                            |_| {},
                            Text::dynamic(move || {
                                r.set(r.get() + 1);
                                text.get().to_string()
                            }),
                        ),
                    )
                    .into()
                } else {
                    Text::new("old").bold().into()
                }
            }))
            .child(Button::new("swap").on_click(move || swap.set(true)))
            .child(Button::new("text").on_click(move || text.set("b")))
            .into()
    })));
    let old = created(&init, "old");
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "swap"),
    });
    assert_eq!(runs.get(), 1, "bound once");
    assert!(
        !batch
            .iter()
            .any(|m| matches!(m, Mutation::SetProp { id, .. } if *id == old)),
        "nothing sent to the widget being replaced: {batch:?}"
    );
    let new = created(&batch, "a");
    assert_ne!(new, old, "a bold label cannot be reused");
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "text"),
    });
    assert_eq!(runs.get(), 2, "one run per change");
    let texts: Vec<_> = batch
        .iter()
        .filter(|m| {
            matches!(
                m,
                Mutation::SetProp {
                    prop: Prop::Text(_),
                    ..
                }
            )
        })
        .collect();
    assert_eq!(
        texts,
        [&Mutation::SetProp {
            id: new,
            prop: Prop::Text("b".into())
        }]
    );
}

#[test]
fn a_caught_panic_in_a_scoped_build_leaves_no_theme_behind() {
    use std::panic::{catch_unwind, AssertUnwindSafe};
    let core = UiCore::new(App::new().window(Window::new("t", || {
        ThemeScope::new_with(Theme::aluminium().with_name("abandoned"), || -> View {
            panic!("pane failed to build")
        })
        .into()
    })));
    core.set_measurer(HeuristicMeasurer);
    core.set_panic_policy(crate::runtime::PanicPolicy::Unwind);
    let caught = catch_unwind(AssertUnwindSafe(|| core.init()));
    assert!(caught.is_err());
    assert_eq!(use_theme().get().name, "System");
}

// ---------------------------------------------------------------------------
// Text roles and the platform body font.

struct BodyMetrics(f32);
impl PlatformMetrics for BodyMetrics {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> TextStyle {
        TextStyle {
            size: self.0,
            ..TextStyle::default()
        }
    }
    fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
        DefaultMetrics.system_color(color, appearance)
    }
}

fn role_props(theme: Theme, body: Option<f32>, text: fn() -> Text) -> Vec<Prop> {
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", move || text().into()))
            .theme(theme),
    );
    core.set_measurer(HeuristicMeasurer);
    if let Some(body) = body {
        core.set_metrics(BodyMetrics(body));
    }
    let init = core.init();
    create_props(&init, created_kind(&init, WidgetKind::Label))
}

#[test]
fn text_roles_come_from_the_theme_and_the_platform_body_font() {
    let title = || Text::new("Title").text_style(TextRole::Title2);
    let props = role_props(Theme::aluminium(), None, title);
    assert!(props.contains(&Prop::FontSize(20.0)));
    assert!(props.contains(&Prop::Bold(true)));
    let props = role_props(Theme::macos(), None, title);
    assert!(
        props.contains(&Prop::FontSize(17.0)),
        "macOS Title2 at 13pt"
    );
    assert!(props.contains(&Prop::Bold(false)));
    // The system scale starts from the platform body font: twice the body,
    // twice the title.
    let props = role_props(Theme::macos(), Some(26.0), title);
    assert!(props.contains(&Prop::FontSize(34.0)));
    // A fixed scale ignores the platform body.
    let props = role_props(Theme::aluminium(), Some(26.0), title);
    assert!(props.contains(&Prop::FontSize(20.0)));
}

#[test]
fn switching_type_scale_re_measures_role_text_in_place() {
    let theme = signal(Theme::aluminium());
    let (core, init) = core(
        App::new()
            .window(Window::new("t", move || {
                Column::new()
                    .child(Text::new("Heading").text_style(TextRole::LargeTitle))
                    .child(
                        Button::new("switch")
                            .control_style(ControlStyle::Native)
                            .on_click(move || theme.set(Theme::system())),
                    )
                    .into()
            }))
            .theme(theme),
    );
    let heading = created(&init, "Heading");
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "switch"),
    });
    assert!(set_props(&batch, heading).contains(&Prop::FontSize(26.0)));
    assert!(set_props(&batch, heading).contains(&Prop::Bold(false)));
    assert!(
        batch
            .iter()
            .any(|m| matches!(m, Mutation::SetFrame { id, .. } if *id == heading)),
        "a smaller font relayouts the label"
    );
    assert!(!batch
        .iter()
        .any(|m| matches!(m, Mutation::Create { .. } | Mutation::Destroy { .. })));
}

#[test]
fn use_theme_is_reactive_in_dynamic_props() {
    let theme = signal(Theme::aluminium());
    let (core, init) = core(
        App::new()
            .window(Window::new("t", move || {
                let current = use_theme();
                Column::new()
                    .child(Text::dynamic(move || {
                        format!("theme {}", current.with(|t| t.name.clone()))
                    }))
                    .child(
                        Button::new("switch")
                            .control_style(ControlStyle::Native)
                            .on_click(move || theme.set(Theme::system())),
                    )
                    .into()
            }))
            .theme(theme),
    );
    let label = created(&init, "theme Aluminium");
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "switch"),
    });
    assert!(set_props(&batch, label).contains(&Prop::Text("theme System".into())));
}

// ---------------------------------------------------------------------------
// Resolution rules and presets.

#[test]
fn colours_resolve_through_aliases_and_fall_back_on_cycles() {
    let mut theme = Theme::aluminium();
    theme.colors.set(ColorToken::FocusRing, ColorToken::Accent);
    assert_eq!(
        theme.resolve(ColorToken::FocusRing, Appearance::Dark),
        dark(&theme, ColorToken::Accent)
    );
    // A cycle falls back to the system theme's colour for the token.
    theme
        .colors
        .set(ColorToken::Label, ColorToken::SecondaryLabel);
    theme
        .colors
        .set(ColorToken::SecondaryLabel, ColorToken::Label);
    assert_eq!(
        theme.resolve(ColorToken::Label, Appearance::Light),
        SystemColor::Label.into()
    );
    // Static colours ignore the theme and appearance.
    assert_eq!(theme.resolve(RED, Appearance::Dark), RED.into());
    assert_eq!(
        theme.resolve(SystemColor::Link, Appearance::Dark),
        SystemColor::Link.into()
    );
    assert_eq!(
        theme.resolve(Color::adaptive(RED, BLUE), Appearance::Dark),
        BLUE.into()
    );
}

#[test]
fn exactly_max_token_aliases_resolve() {
    // A chain of `n` token-to-token aliases starting at ALL[0] and ending in
    // red.
    fn chain(n: usize) -> Theme {
        let mut theme = Theme::aluminium();
        for i in 0..n {
            theme.colors.set(ColorToken::ALL[i], ColorToken::ALL[i + 1]);
        }
        theme.colors.set(ColorToken::ALL[n], RED);
        theme
    }
    let first = ColorToken::ALL[0];
    let at_limit = chain(MAX_TOKEN_ALIASES);
    assert_eq!(at_limit.resolve(first, Appearance::Light), RED.into());
    assert!(!Color::from(first).reads_appearance(&at_limit, false));
    let over = chain(MAX_TOKEN_ALIASES + 1);
    assert_eq!(
        over.resolve(first, Appearance::Light),
        Theme::macos().resolve(first, Appearance::Light),
        "one alias too many falls back to the macOS colour"
    );
}

#[test]
fn appearance_is_tracked_only_when_it_can_change_the_result() {
    let system = Theme::macos();
    assert!(!Color::from(ColorToken::Label).reads_appearance(&system, false));
    assert!(Color::from(ColorToken::Danger).reads_appearance(&system, false));
    assert!(Color::adaptive(RED, BLUE).reads_appearance(&system, false));
    assert!(!Color::from(RED).reads_appearance(&system, false));
}

#[test]
fn system_preset_maps_tokens_to_system_colours() {
    let theme = Theme::macos();
    let expect = [
        (ColorToken::Label, SystemColor::Label),
        (ColorToken::SecondaryLabel, SystemColor::SecondaryLabel),
        (ColorToken::TertiaryLabel, SystemColor::TertiaryLabel),
        (ColorToken::Accent, SystemColor::Accent),
        (ColorToken::WindowBackground, SystemColor::WindowBackground),
        (
            ColorToken::ControlBackground,
            SystemColor::ControlBackground,
        ),
        (ColorToken::Separator, SystemColor::Separator),
    ];
    for (token, system) in expect {
        assert_eq!(theme.colors.get(token), Color::System(system), "{token:?}");
    }
    for token in ColorToken::ALL {
        assert!(
            !matches!(theme.colors.get(token), Color::Token(_)),
            "the fallback palette must not alias ({token:?})"
        );
    }
}

#[test]
fn aluminium_preset_has_light_and_dark_values_for_every_token() {
    let theme = Theme::aluminium();
    for token in ColorToken::ALL {
        let (l, d) = (light(&theme, token), dark(&theme, token));
        assert!(matches!(l, ColorValue::Rgba(_)), "{token:?} is concrete");
        assert_ne!(l, d, "{token:?} differs between light and dark");
    }
    for role in TextRole::ALL {
        assert!(theme.type_scale.get(role).size > 0.0);
    }
}

#[test]
fn component_states_inherit_from_rest() {
    let theme = Theme::aluminium();
    let bordered = theme.components.button.bordered;
    let hover = bordered.resolve(ControlState::Hover);
    assert_eq!(hover.background, Some(ColorToken::FillHover.into()));
    assert_eq!(hover.foreground, bordered.rest.foreground);
    assert_eq!(
        hover.radius.map(|r| r.resolve(&theme)),
        Some(theme.metrics.radius.medium)
    );
    assert_eq!(bordered.resolve(ControlState::Rest), bordered.rest);
}

#[test]
fn component_styles_read_the_theme_metrics_when_resolved() {
    let mut theme = Theme::aluminium();
    theme.metrics.radius.medium = 27.0;
    theme.metrics.radius.small = 3.0;
    theme.metrics.spacing.md = 21.0;
    theme.metrics.stroke.regular = 2.0;
    theme.metrics.control_height_small = 30.0;
    let m = &theme;
    let c = &theme.components;
    for button in [c.button.bordered, c.button.prominent, c.button.plain] {
        let rest = button.resolve(ControlState::Rest);
        assert_eq!(rest.radius.unwrap().resolve(m), 27.0);
        assert_eq!(rest.padding.unwrap().resolve(m).left, 21.0);
    }
    let field = c.text_field.resolve(ControlState::Focused);
    assert_eq!(field.radius.unwrap().resolve(m), 27.0);
    assert_eq!(field.border_width.unwrap().resolve(m), 2.0);
    assert_eq!(c.checkbox.rest.radius.unwrap().resolve(m), 3.0);
    assert_eq!(c.switch.rest.radius.unwrap().resolve(m), 15.0, "a pill");
    // Fixed lengths stay fixed.
    let fixed = StateStyle::default().radius(5.0).padding((1.0, 2.0));
    assert_eq!(fixed.radius.unwrap().resolve(m), 5.0);
    assert_eq!(
        fixed.padding.unwrap().resolve(m),
        crate::Edges::symmetric(1.0, 2.0)
    );
    // A scope that edits the metrics restyles its subtree's components.
    let ui = HeadlessUi::new(
        App::new()
            .window(Window::new("t", || {
                ThemeScope::modify_with(
                    |t| t.metrics.radius.medium = 27.0,
                    || {
                        let radius = use_theme()
                            .with(|t| t.components.button.bordered.rest.radius.unwrap().resolve(t));
                        Text::new(format!("radius {radius}"))
                    },
                )
                .into()
            }))
            .theme(Theme::aluminium()),
    );
    assert!(ui.has_text("radius 27"), "{:?}", ui.texts());
}

#[test]
fn reduced_motion_collapses_durations() {
    let motion = Theme::aluminium().motion;
    assert_eq!(motion.effective(false), motion);
    let reduced = motion.effective(true);
    assert!(reduced.short.is_zero() && reduced.medium.is_zero() && reduced.long.is_zero());
    assert_eq!(reduced.easing, motion.easing);
}

/// The `SetWindowBackground` mutations in `batch`.
fn window_backgrounds(batch: &[Mutation]) -> Vec<WindowBackground> {
    batch
        .iter()
        .filter_map(|m| match m {
            Mutation::SetWindowBackground { window, background } => {
                assert_eq!(*window, WINDOW);
                Some(*background)
            }
            _ => None,
        })
        .collect()
}

fn window_background_core(theme: impl Into<ThemeSource>, updates: bool) -> (UiCore, Vec<Mutation>) {
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", || Text::new("x").into()))
            .theme(theme),
    );
    core.set_measurer(HeuristicMeasurer);
    core.set_capabilities(crate::protocol::Capabilities {
        window_background_updates: updates,
        ..Default::default()
    });
    let init = core.init();
    (core, init)
}

#[test]
fn a_kit_paints_its_window_and_a_preset_hands_it_back_to_the_platform() {
    let theme = signal(Theme::aluminium());
    let (core, init) = window_background_core(theme, true);
    let kit = Theme::aluminium();
    assert_eq!(
        kit.window_background,
        Some(Color::Token(ColorToken::WindowBackground))
    );
    let create = init
        .iter()
        .position(|m| matches!(m, Mutation::CreateWindow { .. }))
        .expect("CreateWindow");
    let set = init
        .iter()
        .position(|m| matches!(m, Mutation::SetWindowBackground { .. }))
        .expect("the kit's window background is sent");
    assert!(create < set, "SetWindowBackground follows CreateWindow");
    assert_eq!(
        window_backgrounds(&init),
        [WindowBackground::Solid(light(
            &kit,
            ColorToken::WindowBackground
        ))]
    );

    // The window's appearance re-resolves the colour.
    let batch = core.handle_event(Event::WindowAppearanceChanged {
        window: WINDOW,
        appearance: Appearance::Dark,
    });
    assert_eq!(
        window_backgrounds(&batch),
        [WindowBackground::Solid(dark(
            &kit,
            ColorToken::WindowBackground
        ))]
    );

    // A preset leaves the window to the platform again; a second preset
    // sends nothing.
    theme.set(Theme::macos());
    let batch = core.flush();
    assert_eq!(window_backgrounds(&batch), [WindowBackground::Default]);
    theme.set(Theme::fluent());
    assert!(window_backgrounds(&core.flush()).is_empty());
}

#[test]
fn window_backgrounds_wait_for_the_capability_and_yield_to_the_app() {
    // A backend without the capability is never sent one.
    let (core, init) = window_background_core(signal(Theme::aluminium()), false);
    assert!(window_backgrounds(&init).is_empty());
    let batch = core.handle_event(Event::WindowAppearanceChanged {
        window: WINDOW,
        appearance: Appearance::Dark,
    });
    assert!(window_backgrounds(&batch).is_empty());

    // An app that chose the window's background keeps it.
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", || Text::new("x").into()).background(WindowBackground::Glass))
            .theme(Theme::aluminium()),
    );
    core.set_measurer(HeuristicMeasurer);
    core.set_capabilities(crate::protocol::Capabilities {
        window_background_updates: true,
        ..Default::default()
    });
    assert!(window_backgrounds(&core.init()).is_empty());
}
