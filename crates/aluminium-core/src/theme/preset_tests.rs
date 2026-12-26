//! Platform preset tests: `Theme::system()` follows the backend's platform,
//! the headless default stays macOS, presets carry their platform's values,
//! switching presets and kits patches in place, and high contrast follows
//! the platform's setting.

use super::*;
use crate::headless::HeadlessUi;
use crate::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics};
use crate::protocol::{
    ControlSize, Environment, Event, HeuristicMeasurer, Mutation, SystemColor, WidgetId, WidgetKind,
};
use crate::reactive::signal;
use crate::view::{Button, Column, Row, Surface, Text};
use crate::{UiCore, Window};
use kit::{Density, RadiusScale, TypeRamp};
use std::cell::RefCell;
use std::rc::Rc;

/// `DefaultMetrics` reporting another platform (and optionally other
/// layout metrics).
struct On(Platform, Option<LayoutMetrics>);

impl PlatformMetrics for On {
    fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
        DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> crate::protocol::TextStyle {
        DefaultMetrics.body_font()
    }
    fn system_color(&self, c: SystemColor, a: Appearance) -> Rgba {
        DefaultMetrics.system_color(c, a)
    }
    fn platform(&self) -> Platform {
        self.0
    }
    fn layout_metrics(&self) -> LayoutMetrics {
        self.1
            .unwrap_or_else(|| LayoutMetrics::for_platform(self.0))
    }
}

/// What a window's builder sees with `metrics` and no app theme:
/// `Theme::system()`, `use_theme()`, and the props of a label coloured
/// with `ColorToken::Label`.
fn seen_with(metrics: impl PlatformMetrics + 'static) -> (Theme, Theme, Vec<Prop>) {
    let seen = Rc::new(RefCell::new(None));
    let out = seen.clone();
    let core = UiCore::new(App::new().window(Window::new("t", move || {
        *out.borrow_mut() = Some((Theme::system(), use_theme().get()));
        Text::new("label").color(ColorToken::Label).into()
    })));
    core.set_measurer(HeuristicMeasurer);
    core.set_metrics(metrics);
    let init = core.init();
    let props = init
        .iter()
        .find_map(|m| match m {
            Mutation::Create {
                kind: WidgetKind::Label,
                props,
                ..
            } => Some(props.clone()),
            _ => None,
        })
        .expect("the label");
    let (system, nearest) = seen.borrow_mut().take().expect("built");
    (system, nearest, props)
}

/// Acceptance: with a test `PlatformMetrics` reporting each platform in
/// turn, `Theme::system()` returns the matching preset, and so does the
/// fallback an app with no theme reads.
#[test]
fn system_returns_the_preset_for_the_backends_platform() {
    for (platform, preset) in [
        (Platform::MacOS, Theme::macos()),
        (Platform::Windows, Theme::fluent()),
        (Platform::Linux, Theme::adwaita()),
    ] {
        let (system, nearest, props) = seen_with(On(platform, None));
        let expected = preset.clone().with_name("System");
        assert_eq!(system, expected, "{platform:?}");
        assert_eq!(nearest, expected, "{platform:?}: the fallback");
        let label = preset.resolve(ColorToken::Label, Appearance::Light);
        assert!(
            props.contains(&Prop::TextColor(Some(label))),
            "{platform:?}: {props:?}"
        );
    }
    // The presets really differ where it shows: macOS and Windows resolve
    // Label to the system colour, libadwaita to its own foreground.
    assert_eq!(
        Theme::fluent().resolve(ColorToken::Label, Appearance::Light),
        ColorValue::System(SystemColor::Label)
    );
    assert_eq!(
        Theme::adwaita().resolve(ColorToken::Label, Appearance::Light),
        ColorValue::Rgba(Rgba::new(0, 0, 0, 204))
    );
}

/// `Theme::system()` asks the backend for its layout metrics, so a backend
/// that measures its containers is honoured.
#[test]
fn system_carries_the_layout_metrics_the_backend_reports() {
    let measured = LayoutMetrics::gnome().with(Space::Control, 7.0);
    let (system, _, _) = seen_with(On(Platform::Linux, Some(measured)));
    assert_eq!(system.layout, measured);
    assert_eq!(system.colors, Theme::adwaita().colors);
}

/// Acceptance (second half): the headless default is the macOS preset with
/// `DefaultMetrics`, so goldens recorded before Phase C do not move.
#[test]
fn the_headless_default_is_the_macos_preset() {
    let (system, nearest, props) = seen_with(DefaultMetrics);
    assert_eq!(system, Theme::macos().with_name("System"));
    assert_eq!(nearest, system);
    assert!(props.contains(&Prop::TextColor(Some(SystemColor::Label.into()))));
    // The same through `HeadlessUi`, which installs no metrics.
    let seen = Rc::new(RefCell::new(None));
    let out = seen.clone();
    let _ui = HeadlessUi::new(App::new().window(Window::new("t", move || {
        *out.borrow_mut() = Some(use_theme().get());
        Column::new().into()
    })));
    assert_eq!(seen.borrow().clone(), Some(system));
}

/// The macOS preset keeps every value the former `Theme::system()` had for
/// the sixteen original tokens, the type scale and the metrics.
#[test]
fn the_macos_preset_keeps_the_former_system_values() {
    let t = Theme::macos();
    let c = &t.colors;
    let adaptive = |l: Rgba, d: Rgba| Color::Adaptive { light: l, dark: d };
    assert_eq!(c.label, Color::System(SystemColor::Label));
    // Changed on purpose (WAVE4B §2.3): the platform's text-on-accent
    // colour (white on macOS) rather than a fixed white.
    assert_eq!(c.on_accent, Color::System(SystemColor::TextOnAccent));
    assert_eq!(
        c.elevated_background,
        Color::System(SystemColor::ControlBackground)
    );
    assert_eq!(
        c.fill_hover,
        adaptive(Rgba::new(0, 0, 0, 13), Rgba::new(255, 255, 255, 18))
    );
    assert_eq!(
        c.danger,
        adaptive(Rgba::rgb(255, 59, 48), Rgba::rgb(255, 69, 58))
    );
    assert_eq!(
        c.success,
        adaptive(Rgba::rgb(40, 167, 69), Rgba::rgb(48, 209, 88))
    );
    assert_eq!(t.type_scale.title2.size, 17.0);
    assert!(t.type_scale.relative_to_platform_body);
    let m = &t.metrics;
    assert_eq!(
        (m.radius.small, m.radius.medium, m.radius.large),
        (4.0, 6.0, 10.0)
    );
    assert_eq!(
        (
            m.control_height_small,
            m.control_height_regular,
            m.control_height_large
        ),
        (19.0, 24.0, 30.0)
    );
    assert_eq!((m.focus_ring_width, m.focus_ring_offset), (3.0, 0.0));
    assert_eq!(t.control_style, ControlStyle::Auto);
}

/// D2: the Fluent preset carries WinUI 3's values.
#[test]
fn the_fluent_preset_carries_winui_values() {
    let t = Theme::fluent();
    let r: Vec<f32> = Radius::ALL.iter().map(|&s| t.radius(s)).collect();
    assert_eq!(r, [0.0, 2.0, 4.0, 8.0, 12.0, 999.0]);
    assert_eq!(t.metrics.control_height_regular, 32.0);
    let ramp = |role| {
        let s = t.type_scale.get(role);
        (s.size, s.line_height, s.weight)
    };
    assert_eq!(ramp(TextRole::Body), (14.0, 20.0, FontWeight::REGULAR));
    assert_eq!(ramp(TextRole::Headline), (14.0, 20.0, FontWeight::SEMIBOLD));
    assert_eq!(ramp(TextRole::Title2), (20.0, 28.0, FontWeight::SEMIBOLD));
    assert_eq!(ramp(TextRole::Title1), (28.0, 36.0, FontWeight::SEMIBOLD));
    assert_eq!(
        ramp(TextRole::LargeTitle),
        (40.0, 52.0, FontWeight::SEMIBOLD)
    );
    assert_eq!(ramp(TextRole::Caption), (12.0, 16.0, FontWeight::REGULAR));
    let light = |token| t.resolve(token, Appearance::Light);
    let dark = |token| t.resolve(token, Appearance::Dark);
    // The user's accent; WinUI's base background and critical colour.
    assert_eq!(light(ColorToken::Accent), SystemColor::Accent.into());
    assert_eq!(
        light(ColorToken::WindowBackground),
        Rgba::rgb(243, 243, 243).into()
    );
    assert_eq!(
        dark(ColorToken::WindowBackground),
        Rgba::rgb(32, 32, 32).into()
    );
    assert_eq!(light(ColorToken::Danger), Rgba::rgb(196, 43, 28).into());
    assert_eq!(t.motion.short, std::time::Duration::from_millis(83));
    assert_eq!(t.idiom, Idiom::windows());
    assert_eq!(t.layout, LayoutMetrics::windows());
    // Under a contrast theme the backgrounds come from the theme.
    assert_eq!(
        t.resolve_with(ColorToken::ControlBackground, Appearance::Light, true),
        SystemColor::ControlBackground.into()
    );
}

/// D1: the Adwaita preset carries libadwaita 1.5's values.
#[test]
fn the_adwaita_preset_carries_libadwaita_values() {
    let t = Theme::adwaita();
    assert_eq!(t.radius(Radius::Medium), 6.0);
    assert_eq!(t.radius(Radius::Large), 12.0);
    assert_eq!(t.metrics.control_height_regular, 34.0);
    let light = |token| t.resolve(token, Appearance::Light);
    let dark = |token| t.resolve(token, Appearance::Dark);
    // The accent is the desktop's (see `the_system_preset_follows_the_platforms_accent`).
    assert_eq!(light(ColorToken::Accent), SystemColor::Accent.into());
    assert_eq!(
        light(ColorToken::WindowBackground),
        Rgba::rgb(250, 250, 250).into()
    );
    assert_eq!(
        dark(ColorToken::WindowBackground),
        Rgba::rgb(36, 36, 36).into()
    );
    assert_eq!(
        dark(ColorToken::ControlBackground),
        Rgba::rgb(30, 30, 30).into()
    );
    assert_eq!(light(ColorToken::Danger), Rgba::rgb(192, 28, 40).into());
    assert_eq!(t.type_scale.title1.weight, FontWeight(800));
    assert_eq!(t.idiom, Idiom::gnome());
    assert_eq!(t.layout, LayoutMetrics::gnome());
}

// ---------------------------------------------------------------------------
// Switching presets and kits

/// A theme-rs-shaped window: the type ramp, a swatch per colour token, and
/// token-spaced stacks, with a button per theme.
fn switcher(themes: Vec<Theme>) -> (UiCore, Vec<Mutation>, Vec<WidgetId>) {
    let names: Vec<String> = (0..themes.len()).map(|i| format!("theme {i}")).collect();
    let current = signal(themes[0].clone());
    let buttons = names.clone();
    let core =
        UiCore::new(
            App::new()
                .window(Window::new("t", move || {
                    let swatches = ColorToken::ALL.chunks(5).map(|tokens| {
                        Row::new()
                            .gap(Space::Control)
                            .children(tokens.iter().map(|&t| {
                                Surface::new()
                                    .background(ColorToken::ControlBackground)
                                    .border_color(ColorToken::Border)
                                    .padding(Space::Sm)
                                    .child(
                                        Text::new(format!("{t:?}"))
                                            .color(t)
                                            .text_style(TextRole::Caption),
                                    )
                            }))
                    });
                    let ramp = TextRole::ALL
                        .iter()
                        .map(|&role| Text::new(format!("{role:?}")).text_style(role));
                    let themes = themes.clone();
                    Column::new()
                        .padding(Space::WindowMargin)
                        .gap(Space::Group)
                        .child(Row::new().gap(Space::Button).children(
                            buttons.iter().enumerate().map(|(i, name)| {
                                let theme = themes[i].clone();
                                // Native whatever the theme's tier: the
                                // switch is about tokens, not tiers.
                                Button::new(name.clone())
                                    .control_style(ControlStyle::Native)
                                    .on_click(move || current.set(theme.clone()))
                            }),
                        ))
                        .child(Column::new().gap(Space::Related).children(ramp))
                        .child(Column::new().gap(Space::Control).children(swatches))
                        .into()
                }))
                .theme(current),
        );
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    let ids = names
        .iter()
        .map(|name| {
            init.iter()
                .find_map(|m| match m {
                    Mutation::Create { id, props, .. }
                        if props.contains(&Prop::Text(name.clone())) =>
                    {
                        Some(*id)
                    }
                    _ => None,
                })
                .expect("a theme button")
        })
        .collect();
    (core, init, ids)
}

/// Acceptance: switching between presets and kits emits `SetProp`, plus
/// `SetFrame` where metrics differ, and never `Create` or `Destroy`.
#[test]
fn switching_presets_and_kits_patches_props_and_frames_only() {
    let custom = DesignKit::new("Compact")
        .accent(Rgba::rgb(0xE8, 0x59, 0x0C))
        .density(Density::Compact)
        .radius(RadiusScale::sharp())
        .type_scale(TypeRamp::new(
            crate::protocol::FontFamily::System,
            12.0,
            1.33,
        ))
        .build();
    let themes = vec![
        Theme::aluminium(),
        Theme::macos(),
        Theme::fluent(),
        Theme::adwaita(),
        DesignKit::fluent().build(),
        custom,
        Theme::aluminium(),
    ];
    let (core, _, buttons) = switcher(themes);
    let mut frames = 0;
    let mut props = 0;
    for (i, &button) in buttons.iter().enumerate().skip(1) {
        let batch = core.handle_event(Event::Clicked { id: button });
        assert!(!batch.is_empty(), "switch {i} changed nothing");
        for m in &batch {
            match m {
                Mutation::SetProp { .. } => props += 1,
                Mutation::SetFrame { .. } => frames += 1,
                other => panic!("switch {i}: unexpected {other:?}"),
            }
        }
    }
    assert!(props > 0 && frames > 0, "props {props}, frames {frames}");
    // A switch between two themes with the same metrics moves nothing.
    let same_metrics = DesignKit::aluminium()
        .accent(Rgba::rgb(200, 30, 90))
        .build();
    let (core, _, buttons) = switcher(vec![Theme::aluminium(), same_metrics]);
    let batch = core.handle_event(Event::Clicked { id: buttons[1] });
    assert!(!batch.is_empty());
    assert!(
        batch.iter().all(|m| matches!(m, Mutation::SetProp { .. })),
        "{batch:?}"
    );
}

// ---------------------------------------------------------------------------
// Contrast

fn environment(increase_contrast: bool) -> Event {
    Event::EnvironmentChanged(Environment {
        increase_contrast,
        ..Environment::default()
    })
}

/// Two labels, coloured with a literal token that has a high-contrast
/// override (`StrongBorder`) and a system one (`Label`).
fn contrast_app(theme: Theme) -> (UiCore, Vec<Mutation>, WidgetId, WidgetId) {
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", || {
                Column::new()
                    .child(Text::new("strong").color(ColorToken::StrongBorder))
                    .child(Text::new("label").color(ColorToken::Label))
                    .into()
            }))
            .theme(theme),
    );
    core.set_measurer(HeuristicMeasurer);
    let init = core.init();
    let id = |text: &str| {
        init.iter()
            .find_map(|m| match m {
                Mutation::Create { id, props, .. } if props.contains(&Prop::Text(text.into())) => {
                    Some(*id)
                }
                _ => None,
            })
            .expect("label")
    };
    let (strong, label) = (id("strong"), id("label"));
    (core, init, strong, label)
}

fn colours(batch: &[Mutation], target: WidgetId) -> Vec<Prop> {
    batch
        .iter()
        .filter_map(|m| match m {
            Mutation::SetProp { id, prop } if *id == target => Some(prop.clone()),
            Mutation::Create { id, props, .. } if *id == target => props
                .iter()
                .find(|p| matches!(p, Prop::TextColor(_)))
                .cloned(),
            _ => None,
        })
        .collect()
}

/// `Contrast::System` (every preset's default) follows the platform's
/// "increase contrast" setting: tokens with a high-contrast colour patch
/// with `SetProp`; system colours, which the backend already adapts, do
/// not re-fire.
#[test]
fn high_contrast_follows_the_platform_setting() {
    let theme = Theme::macos();
    let standard = theme.resolve_with(ColorToken::StrongBorder, Appearance::Light, false);
    let high = theme.resolve_with(ColorToken::StrongBorder, Appearance::Light, true);
    assert_ne!(standard, high);
    let (core, init, strong, label) = contrast_app(theme);
    assert_eq!(colours(&init, strong), [Prop::TextColor(Some(standard))]);
    let batch = core.handle_event(environment(true));
    assert!(
        batch.iter().all(|m| matches!(m, Mutation::SetProp { .. })),
        "{batch:?}"
    );
    assert_eq!(colours(&batch, strong), [Prop::TextColor(Some(high))]);
    assert!(
        colours(&batch, label).is_empty(),
        "system colours do not re-fire"
    );
    let batch = core.handle_event(environment(false));
    assert_eq!(colours(&batch, strong), [Prop::TextColor(Some(standard))]);
}

/// A fixed contrast mode ignores the platform's setting.
#[test]
fn a_fixed_contrast_mode_ignores_the_platform() {
    let theme = Theme::adwaita();
    let high = theme.resolve_with(ColorToken::StrongBorder, Appearance::Light, true);
    let (core, init, strong, _) = contrast_app(theme.clone().with_contrast(Contrast::High));
    assert_eq!(colours(&init, strong), [Prop::TextColor(Some(high))]);
    assert!(core.handle_event(environment(false)).is_empty());
    let (core, _, _, _) = contrast_app(theme.with_contrast(Contrast::Standard));
    assert!(core.handle_event(environment(true)).is_empty());
}

/// `with_color` sets a token at every contrast; editing the palette field
/// directly leaves the high-contrast override in place.
#[test]
fn with_color_replaces_a_token_at_every_contrast() {
    let red = Rgba::rgb(200, 0, 0);
    let theme = Theme::macos().with_color(ColorToken::StrongBorder, red);
    assert_eq!(
        theme.resolve_with(ColorToken::StrongBorder, Appearance::Light, true),
        red.into()
    );
    let mut edited = Theme::macos();
    edited.colors.strong_border = red.into();
    assert_ne!(
        edited.resolve_with(ColorToken::StrongBorder, Appearance::Light, true),
        red.into()
    );
    let only_high = Theme::macos().with_high_contrast_color(ColorToken::Label, red);
    assert_eq!(
        only_high.resolve_with(ColorToken::Label, Appearance::Light, true),
        red.into()
    );
    assert_eq!(
        only_high.resolve(ColorToken::Label, Appearance::Light),
        SystemColor::Label.into()
    );
}

/// Every elevation level of every preset; `None` is always nothing.
#[test]
fn elevation_levels() {
    for theme in [
        Theme::macos(),
        Theme::fluent(),
        Theme::adwaita(),
        Theme::aluminium(),
    ] {
        assert_eq!(
            theme.elevation.get(Elevation::None),
            ElevationLevel::default()
        );
        let blur = |level| {
            theme
                .elevation
                .get(level)
                .shadow
                .map_or(0.0, |s: Shadow| s.blur)
        };
        assert!(
            blur(Elevation::Raised) < blur(Elevation::Overlay),
            "{}",
            theme.name
        );
        assert!(
            blur(Elevation::Overlay) < blur(Elevation::Dialog),
            "{}",
            theme.name
        );
    }
}

/// New metric tokens resolve, so component styles can refer to them.
#[test]
fn new_metric_tokens_resolve() {
    let t = Theme::fluent();
    assert_eq!(Length::from(Radius::Large).resolve(&t), 8.0);
    assert_eq!(Length::from(Radius::None).resolve(&t), 0.0);
    assert_eq!(Length::from(MetricToken::RadiusXl).resolve(&t), 12.0);
    assert_eq!(Length::from(MetricToken::StrokeStrong).resolve(&t), 2.0);
}

// ---------------------------------------------------------------------------
// Computed themes keep their backend

/// A window whose app theme is computed from `tick` and returns
/// `Theme::system()`: two labels in a row spaced by `Space::Control`, the
/// first coloured with `ColorToken::Label`.
fn computed_system_app(
    metrics: impl PlatformMetrics + 'static,
) -> (
    UiCore,
    Vec<Mutation>,
    crate::reactive::Signal<u32>,
    WidgetId,
    WidgetId,
) {
    let tick = signal(0u32);
    let core = UiCore::new(
        App::new()
            .window(Window::new("t", || {
                Row::new()
                    .gap(Space::Control)
                    .child(Text::new("a").color(ColorToken::Label))
                    .child(Text::new("b"))
                    .into()
            }))
            .theme(ThemeSource::computed(move || {
                tick.get();
                Theme::system()
            })),
    );
    core.set_measurer(HeuristicMeasurer);
    core.set_metrics(metrics);
    let init = core.init();
    let id = |text: &str| {
        init.iter()
            .find_map(|m| match m {
                Mutation::Create { id, props, .. } if props.contains(&Prop::Text(text.into())) => {
                    Some(*id)
                }
                _ => None,
            })
            .expect("label")
    };
    let (a, b) = (id("a"), id("b"));
    (core, init, tick, a, b)
}

/// The last frame `batches` give `target`.
fn last_frame(batches: &[&[Mutation]], target: WidgetId) -> crate::protocol::Rect {
    batches
        .iter()
        .flat_map(|b| b.iter())
        .filter_map(|m| match m {
            Mutation::SetFrame { id, frame } if *id == target => Some(*frame),
            _ => None,
        })
        .next_back()
        .expect("a frame")
}

/// Review finding: a computed theme re-evaluated by a signal written
/// outside the core (no current core) must keep the backend's layout
/// metrics, not fall back to the host's.
#[test]
fn a_computed_system_theme_keeps_the_backends_layout_metrics() {
    let mut layout = LayoutMetrics::macos();
    layout.control = 7.0;
    let (core, init, tick, a, b) = computed_system_app(On(Platform::MacOS, Some(layout)));
    let gap = |batches: &[&[Mutation]]| {
        let (fa, fb) = (last_frame(batches, a), last_frame(batches, b));
        fb.x - (fa.x + fa.width)
    };
    assert_eq!(gap(&[&init]), 7.0);
    tick.set(1);
    let after = core.flush();
    assert_eq!(gap(&[&init, &after]), 7.0, "{after:?}");
}

/// Review finding: the same re-evaluation must keep the backend's
/// platform: Adwaita's literal label colour, not macOS's system colour.
#[test]
fn a_computed_system_theme_keeps_the_backends_platform() {
    let (core, init, tick, a, _) = computed_system_app(On(Platform::Linux, None));
    let adwaita = Theme::adwaita().resolve(ColorToken::Label, Appearance::Light);
    assert_eq!(colours(&init, a), vec![Prop::TextColor(Some(adwaita))]);
    tick.set(1);
    let after = core.flush();
    let changed = colours(&after, a);
    assert!(
        changed.iter().all(|p| *p == Prop::TextColor(Some(adwaita))),
        "the label left Adwaita's palette: {changed:?}"
    );
}

// ---------------------------------------------------------------------------
// The platform's accent

/// Review finding: on Linux, `Theme::system()`'s accent is the backend's
/// `SystemColor::Accent` (GTK resolves it from the active theme and
/// re-applies it when the theme or appearance changes), not a fixed blue. Likewise the link and focus ring, on every platform that reports
/// an accent; libadwaita's #3584E4 is only the reference value.
#[test]
fn the_system_preset_follows_the_platforms_accent() {
    let core = UiCore::new(App::new().window(Window::new("t", || {
        Column::new()
            .child(Text::new("accent").color(ColorToken::Accent))
            .child(Text::new("link").color(ColorToken::Link))
            .child(Text::new("focus").color(ColorToken::FocusRing))
            .into()
    })));
    core.set_measurer(HeuristicMeasurer);
    core.set_metrics(On(Platform::Linux, None));
    let init = core.init();
    let id = |text: &str| {
        init.iter()
            .find_map(|m| match m {
                Mutation::Create { id, props, .. } if props.contains(&Prop::Text(text.into())) => {
                    Some(*id)
                }
                _ => None,
            })
            .expect("label")
    };
    let system = |c: SystemColor| Prop::TextColor(Some(ColorValue::System(c)));
    for (text, color) in [
        ("accent", SystemColor::Accent),
        ("link", SystemColor::Link),
        ("focus", SystemColor::Accent),
    ] {
        assert_eq!(colours(&init, id(text)), [system(color)], "{text}");
    }
    // A new desktop accent is the backend's to paint. The limit of this
    // test: the core sends nothing for it (the props already say
    // `System(Accent)`), so the repaint itself is only observable natively.
    // GTK re-reads its palette when the theme or appearance changes; a
    // portal-only accent change with the same theme and appearance is not
    // repainted yet (its palette is cached by theme name and appearance), a
    // WS-6 fix with its own native test.
    let green = core.handle_event(Event::EnvironmentChanged(Environment {
        accent: Some(Rgba::rgb(46, 194, 126)),
        ..Environment::default()
    }));
    for text in ["accent", "link", "focus"] {
        assert_eq!(
            colours(&green, id(text)),
            [],
            "{text}: the core must not replace a system colour with a literal: {green:?}"
        );
    }
    // Every platform preset that has a platform accent uses it.
    for theme in [Theme::macos(), Theme::fluent(), Theme::adwaita()] {
        assert_eq!(
            theme.colors.get(ColorToken::Accent),
            Color::System(SystemColor::Accent),
            "{}",
            theme.name
        );
    }
    // The reference value stays libadwaita 1.5's blue.
    assert_eq!(
        kit::reference_system_color(
            Platform::Linux,
            SystemColor::Accent,
            Appearance::Light,
            false
        ),
        Rgba::rgb(53, 132, 228)
    );
}

/// Review nit: the default theme is cached by platform context, so lookups
/// in the same context share one theme and a new context rebuilds it.
#[test]
fn the_fallback_theme_is_cached_by_platform_context() {
    let first = fallback();
    assert!(Rc::ptr_eq(&first, &fallback()), "a cache hit");
    let (_, nearest, _) = seen_with(On(Platform::Windows, None));
    assert_eq!(nearest.native_palette, Some(Platform::Windows));
    let again = fallback();
    assert_eq!(again.native_palette, Some(Platform::current()));
}

/// Ruling A (W6-S2b): an app that asks for more contrast never gets less.
/// The Fluent preset's high-contrast palette is the Windows contrast
/// theme's system colours, so with `Contrast::High` it takes them only
/// while a contrast theme is active (the platform reports more contrast).
/// Without one, the selection stays the standard wash under the label
/// rather than turning into the solid accent; under one it is the theme's
/// Highlight and HighlightText. A kit's high-contrast colours are its
/// own, and `Contrast::High` still applies them whatever the platform
/// reports.
#[test]
fn the_fluent_preset_asked_for_high_contrast_follows_the_os_contrast_theme() {
    use crate::protocol::{Appearance, ColorValue, SystemColor};
    use crate::theme::kit::DesignKit;
    use crate::theme::Contrast;
    let mut fluent = Theme::fluent();
    fluent.contrast = Contrast::High;
    let standard = Theme::fluent();
    for appearance in [Appearance::Light, Appearance::Dark] {
        for token in [ColorToken::SelectedBackground, ColorToken::SelectedLabel] {
            assert_eq!(
                fluent.resolve_with(token, appearance, false),
                standard.resolve_with(token, appearance, false),
                "{token:?} {appearance:?}, no contrast theme"
            );
        }
        assert_eq!(
            fluent.resolve_with(ColorToken::SelectedBackground, appearance, true),
            ColorValue::System(SystemColor::SelectedContentBackground)
        );
        assert_eq!(
            fluent.resolve_with(ColorToken::SelectedLabel, appearance, true),
            ColorValue::System(SystemColor::SelectedContentText)
        );
    }
    let kit = DesignKit::fluent()
        .contrast(Contrast::High)
        .build_for(Platform::Windows);
    assert!(
        kit.resolves_high(false),
        "a kit's own high contrast applies"
    );
    let mut macos = Theme::macos();
    macos.contrast = Contrast::High;
    assert!(
        macos.resolves_high(false),
        "macOS' increased contrast is the app's to ask for"
    );
    // An explicit Standard is the app's override: it opts out of the OS
    // contrast theme, so its tokens keep their standard entries.
    let standard = Theme::fluent().with_contrast(Contrast::Standard);
    assert!(!standard.resolves_high(true));
    for appearance in [Appearance::Light, Appearance::Dark] {
        for token in [ColorToken::SelectedBackground, ColorToken::SecondaryLabel] {
            assert_eq!(
                standard.resolve_with(token, appearance, true),
                Theme::fluent().resolve(token, appearance),
                "{token:?} {appearance:?}"
            );
        }
    }
}

/// POL-W8: under a contrast theme every outline and divider is the text's
/// colour, as the outlines of cards are. The system's separator, a grey,
/// lost a field's strong bottom stroke and a dialog's edge.
#[test]
fn a_contrast_themes_outlines_are_its_texts_colour() {
    use crate::protocol::{Appearance, ColorValue, SystemColor};
    let theme = Theme::fluent();
    for appearance in [Appearance::Light, Appearance::Dark] {
        for token in [
            ColorToken::Separator,
            ColorToken::Border,
            ColorToken::StrongBorder,
            ColorToken::GroupBorder,
        ] {
            assert_eq!(
                theme.resolve_with(token, appearance, true),
                ColorValue::System(SystemColor::Label),
                "{token:?}"
            );
        }
        assert_ne!(
            theme.resolve_with(ColorToken::Border, appearance, false),
            ColorValue::System(SystemColor::Label),
            "without one, as before"
        );
    }
}
