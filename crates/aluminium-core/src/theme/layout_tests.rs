//! Layout metrics, spacing tokens and idioms: the tables, how a `Space`
//! resolves, and how token spacing on views follows the theme in scope.

use super::*;
use crate::headless::HeadlessUi;
use crate::metrics::{DefaultMetrics, PlatformMetrics};
use crate::protocol::{
    ControlSize, Event, HeuristicMeasurer, Mutation, Rect, SystemColor, WidgetId, WidgetKind,
};
use crate::reactive::signal;
use crate::style::Edges;
use crate::view::{Button, Column, Dyn, Row, Surface, Text};
use crate::{UiCore, Window};

fn frame(ui: &HeadlessUi, text: &str) -> Rect {
    ui.widget(
        ui.find_by_text(text)
            .unwrap_or_else(|| panic!("no {text:?}")),
    )
    .frame
}

/// The vertical distance between the bottom of `a` and the top of `b`.
fn gap_between(ui: &HeadlessUi, a: &str, b: &str) -> f32 {
    let (a, b) = (frame(ui, a), frame(ui, b));
    b.y - (a.y + a.height)
}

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

// ---------------------------------------------------------------------------
// Tables

#[test]
fn the_starting_layout_tables_match_design_system_6_1() {
    let mac = LayoutMetrics::macos();
    assert_eq!(
        (mac.window_margin, mac.control, mac.related, mac.group),
        (20.0, 8.0, 6.0, 20.0)
    );
    assert_eq!((mac.section_header, mac.button), (6.0, 12.0));
    assert_eq!(
        (mac.row_inset_horizontal, mac.row_inset_vertical),
        (12.0, 8.0)
    );
    assert_eq!(
        [ControlSize::Small, ControlSize::Regular, ControlSize::Large].map(|s| mac.row_height(s)),
        [24.0, 28.0, 32.0]
    );
    assert_eq!(mac.content_max_width, None);
    assert_eq!(mac.sidebar_width, WidthRange::new(180.0, 220.0, 320.0));
    assert_eq!(mac.min_hit_target, 20.0);

    let win = LayoutMetrics::windows();
    assert_eq!(
        (win.window_margin, win.control, win.related, win.group),
        // WS-9 Phase D: related 8, group 30 (WAVE4B §2.4).
        (24.0, 8.0, 8.0, 30.0)
    );
    assert_eq!((win.section_header, win.button), (6.0, 8.0));
    assert_eq!(
        (win.row_inset_horizontal, win.row_inset_vertical),
        (16.0, 16.0)
    );
    assert_eq!(win.row_height(ControlSize::Regular), 40.0);
    assert_eq!(win.content_max_width, Some(1000.0));
    assert_eq!(win.sidebar_width, WidthRange::new(48.0, 320.0, 320.0));
    assert_eq!(win.min_hit_target, 32.0);

    let gnome = LayoutMetrics::gnome();
    assert_eq!(
        (
            gnome.window_margin,
            gnome.control,
            gnome.related,
            gnome.group
        ),
        (12.0, 6.0, 6.0, 24.0)
    );
    assert_eq!((gnome.section_header, gnome.button), (12.0, 6.0));
    assert_eq!(
        (gnome.row_inset_horizontal, gnome.row_inset_vertical),
        (12.0, 8.0)
    );
    assert_eq!(gnome.row_height(ControlSize::Regular), 50.0);
    assert_eq!(gnome.content_max_width, Some(600.0));
    // WS-9 Phase D: max-sidebar-width 280 (WAVE4B §2.5).
    assert_eq!(gnome.sidebar_width, WidthRange::new(180.0, 240.0, 280.0));
    assert_eq!(gnome.min_hit_target, 34.0);

    assert_eq!(LayoutMetrics::for_platform(Platform::MacOS), mac);
    assert_eq!(LayoutMetrics::for_platform(Platform::Windows), win);
    assert_eq!(LayoutMetrics::for_platform(Platform::Linux), gnome);
}

#[test]
fn layout_metrics_get_and_set_cover_every_semantic_space() {
    let mut m = LayoutMetrics::macos();
    for (i, space) in Space::ALL.into_iter().enumerate() {
        let value = 100.0 + i as f32;
        m.set(space, value);
        match space {
            Space::Xxs | Space::Xs | Space::Sm | Space::Md | Space::Lg | Space::Xl | Space::Xxl => {
                assert_eq!(m.get(space), None, "{space:?} is a scale step")
            }
            _ => assert_eq!(m.get(space), Some(value), "{space:?}"),
        }
    }
    assert_eq!(
        LayoutMetrics::macos().with(Space::Control, 3.0).control,
        3.0
    );
}

#[test]
fn theme_space_reads_layout_metrics_and_the_spacing_scale() {
    let mut theme = Theme::macos();
    theme.layout = LayoutMetrics::gnome();
    theme.metrics.spacing.md = 13.0;
    assert_eq!(theme.space(Space::WindowMargin), 12.0);
    assert_eq!(theme.space(Space::Control), 6.0);
    assert_eq!(theme.space(Space::RowInsetVertical), 8.0);
    assert_eq!(theme.space(Space::Md), 13.0);
    assert_eq!(theme.space(Space::Xxl), theme.metrics.spacing.xxl);
    // Every space resolves (none panics).
    for space in Space::ALL {
        assert!(theme.space(space) > 0.0, "{space:?}");
    }
    // Lengths and insets carry spaces with a factor.
    assert_eq!(Length::from(Space::Control).resolve(&theme), 6.0);
    assert_eq!(Space::Group.times(-0.5).resolve(&theme), -12.0);
    assert_eq!(
        Insets::ROW.resolve(&theme),
        Edges::symmetric(12.0, 8.0),
        "row insets are horizontal by vertical"
    );
    assert_eq!(Length::Points(3.0).as_points(), Some(3.0));
    assert_eq!(Length::from(Space::Sm).as_points(), None);
    assert_eq!(Insets::from(4.0).as_edges(), Some(Edges::all(4.0)));
    assert_eq!(Insets::from(Space::Sm).as_edges(), None);
}

#[test]
fn presets_carry_their_platform_layout_and_idiom() {
    // Phase A gave every preset macOS's; Phase C gives each its own.
    for (theme, layout, idiom) in [
        (Theme::macos(), LayoutMetrics::macos(), Idiom::macos()),
        (Theme::fluent(), LayoutMetrics::windows(), Idiom::windows()),
        (Theme::adwaita(), LayoutMetrics::gnome(), Idiom::gnome()),
    ] {
        assert_eq!(theme.layout, layout, "{}", theme.name);
        assert_eq!(theme.idiom, idiom, "{}", theme.name);
    }
    // Outside a core, the system theme and a kit's idiom follow the
    // platform this binary was compiled for.
    let compiled = Platform::current();
    assert_eq!(Theme::system().idiom, Idiom::for_platform(compiled));
    assert_eq!(
        Theme::system().layout,
        LayoutMetrics::for_platform(compiled)
    );
    assert_eq!(Theme::aluminium().idiom, Idiom::for_platform(compiled));
    let theme = Theme::macos()
        .with_layout(LayoutMetrics::windows())
        .with_idiom(Idiom::windows());
    assert_eq!(theme.layout, LayoutMetrics::windows());
    assert_eq!(theme.idiom.platform, Platform::Windows);
}

#[test]
fn the_three_idioms() {
    let mac = Idiom::macos();
    assert_eq!(mac.platform, Platform::MacOS);
    assert_eq!(mac.button_order, ButtonOrder::DefaultTrailing);
    assert_eq!(mac.menu_placement, MenuPlacement::GlobalMenuBar);
    assert_eq!(mac.settings_presentation, SettingsPresentation::Window);
    assert_eq!(mac.label_alignment, LabelAlignment::Trailing);

    let win = Idiom::windows();
    assert_eq!(win.platform, Platform::Windows);
    assert_eq!(win.button_order, ButtonOrder::DefaultLeading);
    assert_eq!(win.menu_placement, MenuPlacement::WindowMenuBar);
    assert_eq!(win.settings_presentation, SettingsPresentation::Page);
    assert_eq!(win.label_alignment, LabelAlignment::Leading);

    let gnome = Idiom::gnome();
    assert_eq!(gnome.platform, Platform::Linux);
    assert_eq!(gnome.button_order, ButtonOrder::DefaultTrailing);
    assert_eq!(gnome.menu_placement, MenuPlacement::PrimaryMenu);
    assert_eq!(gnome.settings_presentation, SettingsPresentation::Dialog);
    assert_eq!(gnome.label_alignment, LabelAlignment::Leading);

    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let idiom = Idiom::for_platform(platform);
        assert_eq!(idiom.platform, platform);
        assert_eq!(idiom.form_style, FormStyle::Automatic);
    }
}

#[test]
fn automatic_form_style_follows_the_idiom_and_d5() {
    use FormContext::{Dialog, Page};
    let style = |idiom: Idiom, context| idiom.form_style_for(context);
    // D5: grouped for settings and panes, a label column in dialogs.
    assert_eq!(style(Idiom::macos(), Page), FormStyle::Grouped);
    assert_eq!(style(Idiom::macos(), Dialog), FormStyle::Columns);
    assert_eq!(style(Idiom::windows(), Page), FormStyle::Grouped);
    assert_eq!(style(Idiom::windows(), Dialog), FormStyle::Stacked);
    assert_eq!(style(Idiom::gnome(), Page), FormStyle::Grouped);
    assert_eq!(style(Idiom::gnome(), Dialog), FormStyle::Grouped);
    // An explicit style is used everywhere.
    let mut stacked = Idiom::macos();
    stacked.form_style = FormStyle::Stacked;
    assert_eq!(style(stacked, Page), FormStyle::Stacked);
    assert_eq!(style(stacked, Dialog), FormStyle::Stacked);
}

#[test]
fn platform_metrics_report_a_platform_and_its_layout() {
    // DefaultMetrics is macOS on every host, so headless layout does not
    // depend on where the tests run.
    assert_eq!(DefaultMetrics.platform(), Platform::MacOS);
    assert_eq!(DefaultMetrics.layout_metrics(), LayoutMetrics::macos());

    // A backend that reports only the required methods gets the platform
    // it was compiled for and that platform's starting table.
    struct Bare;
    impl PlatformMetrics for Bare {
        fn control_metrics(&self, k: WidgetKind, s: ControlSize) -> crate::ControlMetrics {
            DefaultMetrics.control_metrics(k, s)
        }
        fn body_font(&self) -> crate::protocol::TextStyle {
            DefaultMetrics.body_font()
        }
        fn system_color(&self, c: SystemColor, a: Appearance) -> Rgba {
            DefaultMetrics.system_color(c, a)
        }
    }
    assert_eq!(Bare.platform(), Platform::current());
    assert_eq!(
        Bare.layout_metrics(),
        LayoutMetrics::for_platform(Platform::current())
    );
    let expected = if cfg!(target_os = "windows") {
        Platform::Windows
    } else if cfg!(target_os = "macos") {
        Platform::MacOS
    } else {
        Platform::Linux
    };
    assert_eq!(Platform::current(), expected);

    // Overriding `platform` alone moves the default layout table with it.
    struct Gnome;
    impl PlatformMetrics for Gnome {
        fn control_metrics(&self, k: WidgetKind, s: ControlSize) -> crate::ControlMetrics {
            DefaultMetrics.control_metrics(k, s)
        }
        fn body_font(&self) -> crate::protocol::TextStyle {
            DefaultMetrics.body_font()
        }
        fn system_color(&self, c: SystemColor, a: Appearance) -> Rgba {
            DefaultMetrics.system_color(c, a)
        }
        fn platform(&self) -> Platform {
            Platform::Linux
        }
    }
    assert_eq!(Gnome.layout_metrics(), LayoutMetrics::gnome());
}

// ---------------------------------------------------------------------------
// Token spacing on views

fn three_labels(gap: Length) -> View {
    Column::new()
        .gap(gap)
        .child(Text::new("a"))
        .child(Text::new("b"))
        .child(Text::new("c"))
        .into()
}

// Acceptance: `.gap(Space::Control)` resolves to the theme's value.
#[test]
fn a_space_gap_resolves_to_the_theme_value() {
    for (layout, expected) in [
        (LayoutMetrics::macos(), 8.0),
        (LayoutMetrics::windows(), 8.0),
        (LayoutMetrics::gnome(), 6.0),
        (LayoutMetrics::macos().with(Space::Control, 17.0), 17.0),
    ] {
        let ui = HeadlessUi::new(
            App::new()
                .window(Window::new("t", || three_labels(Space::Control.into())))
                .theme(Theme::macos().with_layout(layout)),
        );
        assert_eq!(gap_between(&ui, "a", "b"), expected, "{layout:?}");
        assert_eq!(gap_between(&ui, "b", "c"), expected);
    }
    // With no app theme the fallback, `Theme::system()`, applies.
    let ui =
        HeadlessUi::new(App::new().window(Window::new("t", || three_labels(Space::Group.into()))));
    assert_eq!(gap_between(&ui, "a", "b"), 20.0);
    // Scale steps resolve from the spacing scale.
    let ui =
        HeadlessUi::new(App::new().window(Window::new("t", || three_labels(Space::Lg.times(2.0)))));
    assert_eq!(gap_between(&ui, "a", "b"), 32.0);
}

#[test]
fn token_padding_and_margin_resolve_against_the_theme() {
    let theme = Theme::macos().with_layout(LayoutMetrics::windows());
    let ui = HeadlessUi::new(
        App::new()
            .window(Window::new("t", || {
                Column::new()
                    .padding(Space::WindowMargin)
                    .child(Text::new("padded"))
                    .child(
                        Column::new()
                            .margin((Space::RowInsetHorizontal, 3.0))
                            .child(Text::new("margined")),
                    )
                    .child(Row::new().padding(Insets::ROW).child(Text::new("row")))
                    .into()
            }))
            .theme(theme),
    );
    let padded = frame(&ui, "padded");
    assert_eq!((padded.x, padded.y), (24.0, 24.0));
    let margined = frame(&ui, "margined");
    assert_eq!(margined.x, 24.0 + 16.0);
    assert_eq!(margined.y, padded.y + padded.height + 3.0);
    let row = frame(&ui, "row");
    assert_eq!(row.x, 24.0 + 16.0);
    let windows = LayoutMetrics::windows();
    assert_eq!(
        row.y,
        margined.y + margined.height + 3.0 + windows.row_inset_vertical
    );
}

#[test]
fn the_last_spacing_call_wins_whether_static_or_token() {
    let theme = Theme::macos().with_layout(LayoutMetrics::macos().with(Space::Control, 30.0));
    let ui = HeadlessUi::new(
        App::new()
            .window(Window::new("t", || {
                Column::new()
                    .child(
                        Column::new()
                            .gap(Space::Control)
                            .gap(5.0)
                            .child(Text::new("a1"))
                            .child(Text::new("a2")),
                    )
                    .child(
                        Column::new()
                            .gap(5.0)
                            .gap(Space::Control)
                            .child(Text::new("b1"))
                            .child(Text::new("b2")),
                    )
                    .child(
                        // `.style(..)` replaces the whole style, tokens too.
                        Column::new()
                            .gap(Space::Control)
                            .padding(Space::Control)
                            .style(crate::Style::default())
                            .child(Text::new("c1"))
                            .child(Text::new("c2")),
                    )
                    .into()
            }))
            .theme(theme),
    );
    assert_eq!(gap_between(&ui, "a1", "a2"), 5.0);
    assert_eq!(gap_between(&ui, "b1", "b2"), 30.0);
    assert_eq!(gap_between(&ui, "c1", "c2"), 0.0);
    assert_eq!(frame(&ui, "c1").x, 0.0, "the token padding was replaced");
}

// Acceptance: a theme switch that changes a token gap emits SetFrame only.
#[test]
fn a_theme_switch_that_changes_a_token_gap_emits_set_frame_only() {
    let theme = signal(Theme::macos());
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", move || {
                Column::new()
                    .child(Button::new("switch").on_click(move || {
                        theme.update(|t| t.layout.control = 20.0);
                    }))
                    .child(three_labels(Space::Control.into()))
                    .into()
            }))
            .theme(theme),
    );
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    let (b, c) = (created(&init, "b"), created(&init, "c"));
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "switch"),
    });
    assert!(!batch.is_empty(), "the gap changed, so frames move");
    for m in &batch {
        assert!(
            matches!(m, Mutation::SetFrame { .. }),
            "only SetFrame expected, got {m:?} in {batch:#?}"
        );
    }
    let moved: Vec<WidgetId> = batch
        .iter()
        .filter_map(|m| match m {
            Mutation::SetFrame { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(moved, vec![b, c], "only the labels after a gap move");

    // A theme change that leaves the gap alone moves nothing.
    let theme2 = signal(Theme::macos());
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", move || {
                Column::new()
                    .child(Button::new("switch").on_click(move || {
                        theme2.update(|t| t.layout.window_margin = 99.0);
                    }))
                    .child(three_labels(Space::Control.into()))
                    .into()
            }))
            .theme(theme2),
    );
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "switch"),
    });
    assert!(batch.is_empty(), "{batch:#?}");
}

// Acceptance: a ThemeScope with different layout metrics changes gaps
// inside its subtree and not outside.
#[test]
fn a_theme_scope_changes_token_gaps_inside_it_only() {
    let ui = HeadlessUi::new(App::new().window(Window::new("t", || {
        Column::new()
            .gap(Space::Control)
            .child(Text::new("out1"))
            .child(Text::new("out2"))
            .child(ThemeScope::modify(
                |t| t.layout = LayoutMetrics::gnome().with(Space::Control, 25.0),
                Column::new()
                    .gap(Space::Control)
                    .child(Text::new("in1"))
                    .child(Text::new("in2")),
            ))
            .child(Text::new("out3"))
            .into()
    })));
    assert_eq!(gap_between(&ui, "out1", "out2"), 8.0);
    assert_eq!(gap_between(&ui, "in1", "in2"), 25.0);
    // The scope's column is a child of the outer column: outer gaps on
    // either side of it are still the outer theme's.
    assert_eq!(gap_between(&ui, "out2", "in1"), 8.0);
    assert_eq!(gap_between(&ui, "in2", "out3"), 8.0);
}

#[test]
fn token_gaps_survive_a_dyn_rebuild_and_follow_a_scoped_theme_switch() {
    let flip = signal(false);
    let scoped = signal(Theme::macos());
    let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        Column::new()
            .child(Button::new("flip").on_click(move || flip.update(|f| *f = !*f)))
            .child(Button::new("wider").on_click(move || {
                scoped.update(|t| t.layout.control = 40.0);
            }))
            .child(ThemeScope::new(
                scoped,
                Dyn::new(move || {
                    // Same shape both times, so the reconciler reuses the
                    // nodes; only the text differs.
                    let suffix = if flip.get() { "!" } else { "" };
                    Column::new()
                        .gap(Space::Control)
                        .child(Text::new(format!("x{suffix}")))
                        .child(Text::new(format!("y{suffix}")))
                        // A native widget with token padding (the
                        // reconciler's other branch).
                        .child(
                            Surface::new()
                                .padding(Space::Control)
                                .child(Text::new(format!("z{suffix}"))),
                        )
                        .into()
                }),
            ))
            .into()
    })));
    // `z` is inside the surface, so its frame is relative to it: the
    // padding is its origin.
    let inset = |ui: &HeadlessUi, z: &str| frame(ui, z).x;
    assert_eq!(gap_between(&ui, "x", "y"), 8.0);
    assert_eq!(inset(&ui, "z"), 8.0);
    ui.click("flip");
    assert_eq!(gap_between(&ui, "x!", "y!"), 8.0, "reused nodes keep it");
    assert_eq!(inset(&ui, "z!"), 8.0);
    ui.click("wider");
    assert_eq!(gap_between(&ui, "x!", "y!"), 40.0);
    assert_eq!(inset(&ui, "z!"), 40.0);
    ui.click("flip");
    assert_eq!(gap_between(&ui, "x", "y"), 40.0, "and a rebuild after");
    assert_eq!(inset(&ui, "z"), 40.0);
}

/// Astra: an identical `Dyn` rebuild of token-spaced content relaid out
/// the whole tree (849 snapping operations for 32 labels, against 0 with a
/// literal gap). The reused node was patched with the tokens' zero
/// placeholders, then re-set to the resolved values by the token effect:
/// two style changes where there is none.
#[test]
fn an_identical_rebuild_of_token_spaced_content_does_no_more_layout_than_literals() {
    fn rebuild_operations(spacing: fn(Column) -> Column) -> u64 {
        let again = signal(0u32);
        let mut ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
            Column::new()
                .child(Button::new("again").on_click(move || again.update(|n| *n += 1)))
                .child(Dyn::new(move || {
                    again.get();
                    spacing(Column::new())
                        .children((0..32).map(|i| Text::new(format!("row {i}"))))
                        .into()
                }))
                .into()
        })));
        ui.click("again"); // warm up: the first click settles focus and hover
        let before = crate::runtime::__snapping_operations();
        ui.click("again");
        crate::runtime::__snapping_operations() - before
    }
    let literal = rebuild_operations(|c| c.gap(6.0).padding(8.0));
    let token = rebuild_operations(|c| c.gap(Space::Related).padding(Space::Control));
    assert!(
        token <= literal + 16,
        "token-spaced rebuild: {token} operations, literal: {literal}"
    );
}

/// WS-9 Phase D acceptance "tokens in props": a `Surface` built with a
/// token radius and border width follows a theme switch that changes them
/// with `SetProp` on that surface, and nothing else.
#[test]
fn a_surface_with_token_radius_and_border_follows_the_theme_with_set_prop_only() {
    let theme = signal(Theme::macos());
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", move || {
                Column::new()
                    .child(Button::new("switch").on_click(move || {
                        theme.update(|t| {
                            t.metrics.radius_group = 4.0;
                            t.metrics.stroke.hairline = 2.0;
                        });
                    }))
                    .child(
                        // Tall enough for the radius: a corner radius is
                        // capped at half the laid-out box (WS-2C).
                        Surface::new()
                            .height(40.0)
                            .corner_radius(MetricToken::RadiusGroup)
                            .border_width(MetricToken::StrokeHairline)
                            .child(Text::new("inside")),
                    )
                    .into()
            }))
            .theme(theme),
    );
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    let surface = init
        .iter()
        .find_map(|m| match m {
            Mutation::Create {
                id,
                kind: WidgetKind::Surface,
                props,
                ..
            } => {
                assert!(props.contains(&Prop::CornerRadius(10.0)), "{props:?}");
                assert!(props.contains(&Prop::BorderWidth(1.0)), "{props:?}");
                Some(*id)
            }
            _ => None,
        })
        .expect("the surface");
    let batch = core.handle_event(Event::Clicked {
        id: created(&init, "switch"),
    });
    let mut props: Vec<Prop> = batch
        .iter()
        .map(|m| match m {
            Mutation::SetProp { id, prop } if *id == surface => prop.clone(),
            other => panic!("only SetProp on the surface expected, got {other:?}"),
        })
        .collect();
    props.sort_by_key(|p| format!("{p:?}"));
    assert_eq!(props, vec![Prop::BorderWidth(2.0), Prop::CornerRadius(4.0)]);
    // Points stay static props.
    let fixed = Surface::new().corner_radius(6.0).border_width(1.5);
    let view: crate::view::View = fixed.into();
    let crate::view::ViewNode::Element(el) = view.node else {
        panic!("a surface is an element")
    };
    assert!(el.props.contains(&Prop::CornerRadius(6.0)));
    assert!(el.props.contains(&Prop::BorderWidth(1.5)));
}

/// `corner_radii` after a token `corner_radius` wins outright: the token's
/// reactive setter goes too, so a theme change does not bring back one
/// uniform radius (Astra, #45 round 1).
#[test]
fn corner_radii_replace_a_token_corner_radius_for_good() {
    use crate::protocol::CornerRadii;
    let theme = signal(Theme::macos());
    let radii = CornerRadii::new(1.0, 2.0, 3.0, 4.0);
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", move || {
                Surface::new()
                    .corner_radius(MetricToken::RadiusGroup)
                    .corner_radii(radii)
                    .child(Text::new("inside"))
                    .into()
            }))
            .theme(theme),
    );
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    let props = init
        .iter()
        .find_map(|m| match m {
            Mutation::Create {
                kind: WidgetKind::Surface,
                props,
                ..
            } => Some(props.clone()),
            _ => None,
        })
        .expect("the surface");
    assert!(props.contains(&Prop::CornerRadii(radii)), "{props:?}");
    assert!(
        !props.iter().any(|p| matches!(p, Prop::CornerRadius(_))),
        "{props:?}"
    );
    theme.update(|t| t.metrics.radius_group = 42.0);
    let batch = core.flush();
    assert!(
        !batch.iter().any(|m| matches!(
            m,
            Mutation::SetProp {
                prop: Prop::CornerRadius(_),
                ..
            }
        )),
        "{batch:?}"
    );
}

/// WS-9 Phase D task 6: stacks and grids take token padding, which follows
/// the theme in scope.
#[test]
fn stacks_and_grids_take_token_padding() {
    use crate::components::{Grid, HStack, VStack};
    let place = |layout: LayoutMetrics| {
        let ui = HeadlessUi::new(
            App::new()
                .window(Window::new("t", || {
                    Column::new()
                        .child(
                            VStack::new()
                                .padding(Space::WindowMargin)
                                .child(Text::new("v")),
                        )
                        .child(
                            HStack::new()
                                .padding((Space::Group, 3.0))
                                .child(Text::new("h")),
                        )
                        .child(Grid::new().padding(Insets::ROW).row([Text::new("g")]))
                        .into()
                }))
                .theme(Theme::macos().with_layout(layout)),
        );
        ["v", "h", "g"].map(|t| frame(&ui, t))
    };
    let (a, b) = (LayoutMetrics::macos(), LayoutMetrics::gnome());
    let ([va, ha, ga], [vb, hb, gb]) = (place(a), place(b));
    // Each padding moves its child by exactly the change in its token.
    assert_eq!(va.x - vb.x, a.window_margin - b.window_margin);
    assert_eq!(va.y - vb.y, a.window_margin - b.window_margin);
    assert_eq!(ha.x - hb.x, a.group - b.group);
    assert_eq!(ga.x - gb.x, a.row_inset_horizontal - b.row_inset_horizontal);
    // Below the VStack's child: its bottom padding (the token) then the
    // HStack's fixed 3pt, so only the token's change shows.
    assert_eq!(
        (ha.y - (va.y + va.height)) - (hb.y - (vb.y + vb.height)),
        a.window_margin - b.window_margin
    );
    assert_ne!(a.window_margin, b.window_margin, "the tables differ");
    assert_ne!(a.group, b.group, "the tables differ");
}
