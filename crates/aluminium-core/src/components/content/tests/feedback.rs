//! `EmptyState`, `Banner` and `ProgressView`.

use super::polish::{no_clipped_text, spacing_on_scale};
use super::{frame_of, run, tagged, IDIOMS};
use crate::components::content::{tags, Banner, EmptyState, ProgressView, Severity};
use crate::components::Page;
use crate::headless::HeadlessUi;
use crate::protocol::{Rect, WidgetKind};
use crate::reactive::signal;
use crate::theme::Theme;
use crate::view::{Column, Row, Text, View};
use std::cell::Cell;
use std::rc::Rc;

/// The bounding box of the visible widgets in `ids`.
fn union(ui: &HeadlessUi, ids: &[crate::protocol::WidgetId]) -> Rect {
    let frames: Vec<Rect> = ids.iter().map(|id| ui.absolute_frame(*id)).collect();
    let x0 = frames.iter().map(|f| f.x).fold(f32::MAX, f32::min);
    let y0 = frames.iter().map(|f| f.y).fold(f32::MAX, f32::min);
    let x1 = frames
        .iter()
        .map(|f| f.x + f.width)
        .fold(f32::MIN, f32::max);
    let y1 = frames
        .iter()
        .map(|f| f.y + f.height)
        .fold(f32::MIN, f32::max);
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

fn empty() -> EmptyState {
    EmptyState::new("No Contacts")
        .icon("person.crop.circle")
        .message("Contacts you add appear here.")
        .action("New Contact", || {})
}

#[test]
fn an_empty_state_is_centred_in_its_container_at_three_window_sizes() {
    for (name, theme) in IDIOMS {
        for (w, h) in [(320.0, 240.0), (640.0, 480.0), (1280.0, 900.0)] {
            let mut ui = run(theme(), w, h, || empty().into());
            let what = format!("{name} {w}x{h}");
            let content: Vec<_> = ui.widgets.keys().copied().collect();
            let block = union(&ui, &content);
            assert!(
                (block.x + block.width / 2.0 - w / 2.0).abs() <= 1.0,
                "{what}: centred across, {block:?}"
            );
            assert!(
                (block.y + block.height / 2.0 - h / 2.0).abs() <= 1.0,
                "{what}: centred down, {block:?}"
            );
            let title = frame_of(&ui, "No Contacts");
            let message = frame_of(&ui, "Contacts you add appear here.");
            assert!(
                message.y > title.y + title.height,
                "{what}: message under title"
            );
            no_clipped_text(&ui).unwrap_or_else(|e| panic!("{what}: {e}"));
            // And inside a container beside other content.
            ui = run(theme(), w, h, || {
                Row::new()
                    .child(Text::new("Sidebar"))
                    .child(Column::new().grow().child(empty()))
                    .into()
            });
            let sidebar = frame_of(&ui, "Sidebar");
            let content: Vec<_> = ui
                .widgets
                .iter()
                .filter(|(_, wd)| wd.text != "Sidebar")
                .map(|(id, _)| *id)
                .collect();
            let block = union(&ui, &content);
            let left = sidebar.x + sidebar.width;
            assert!(
                (block.x + block.width / 2.0 - (left + (w - left) / 2.0)).abs() <= 1.0,
                "{what}: centred in its column, {block:?}"
            );
        }
    }
}

#[test]
fn an_empty_state_uses_the_theme_for_its_type_and_icon() {
    let ui = run(super::macos(), 400.0, 300.0, || empty().into());
    // The theme `super::macos()` is built from, on every host.
    let theme = crate::theme::Theme::macos();
    let title = &ui.widgets[&tagged(&ui, tags::EMPTY_TITLE)[0]];
    assert_eq!(title.font_size, Some(theme.type_scale.title2.size));
    let icon = ui.widgets[&ui.only(WidgetKind::Image)].frame;
    assert_eq!(icon.width, theme.type_scale.large_title.size * 2.0);
    assert!(ui.has_text("New Contact"));
}

#[test]
fn a_banner_shows_its_severity_and_reports_its_events() {
    for (name, theme) in IDIOMS {
        let theme = theme();
        let open = signal(true);
        let acted = Rc::new(Cell::new(0));
        let a = acted.clone();
        let mut ui = run(theme.clone(), 480.0, 300.0, move || {
            let a = a.clone();
            Page::new()
                .child(crate::view::show(
                    move || open.get(),
                    move || {
                        let a = a.clone();
                        Banner::new(Severity::Warning, "You're offline")
                            .message("Changes are saved here until you reconnect.")
                            .action("Retry", move || a.set(a.get() + 1))
                            .on_dismiss(move || open.set(false))
                            .into()
                    },
                ))
                .into()
        });
        let banner = &ui.widgets[&tagged(&ui, tags::BANNER)[0]];
        assert_eq!(
            banner.a11y_label.as_deref(),
            Some("You're offline"),
            "{name}"
        );
        assert!(banner.border_width > 0.0, "{name}");
        assert_eq!(banner.corner_radius, theme.metrics.radius.medium, "{name}");
        let border = banner.border_color;
        no_clipped_text(&ui).unwrap_or_else(|e| panic!("{name}: {e}"));
        ui.click("Retry");
        assert_eq!(acted.get(), 1, "{name}");
        ui.click("Dismiss");
        assert!(!ui.has_text("You're offline"), "{name}: dismissed");
        // Each severity: filled with its subtle background, bordered in
        // its colour (the design kit's tokens), named here rather than
        // taken from the mapping under test, under a theme where every
        // token has a colour of its own; the rest from the theme's own
        // banner style.
        use crate::theme::ColorToken as T;
        let (mut distinct, rgba) = super::distinct(
            theme.clone(),
            &[
                T::Info,
                T::InfoBackground,
                T::Success,
                T::SuccessBackground,
                T::Warning,
                T::WarningBackground,
                T::Danger,
                T::DangerBackground,
                T::Accent,
            ],
        );
        distinct.components.banner.rest.radius = Some(crate::theme::Length::Points(13.0));
        let expected = [
            (Severity::Info, T::InfoBackground, T::Info),
            (Severity::Success, T::SuccessBackground, T::Success),
            (Severity::Warning, T::WarningBackground, T::Warning),
            (Severity::Error, T::DangerBackground, T::Danger),
        ];
        for (severity, fill, edge) in expected {
            let ui = run(distinct.clone(), 480.0, 200.0, move || -> View {
                Banner::new(severity, "t").into()
            });
            let w = &ui.widgets[&tagged(&ui, tags::BANNER)[0]];
            assert_eq!(w.background, Some(rgba(fill)), "{name} {severity:?}");
            assert_eq!(w.border_color, Some(rgba(edge)), "{name} {severity:?}");
            assert_eq!(
                w.corner_radius, 13.0,
                "{name} {severity:?}: the theme's banner style"
            );
        }
        let colors: Vec<_> = [
            Severity::Info,
            Severity::Success,
            Severity::Warning,
            Severity::Error,
        ]
        .into_iter()
        .map(|severity| {
            let ui = run(theme.clone(), 480.0, 200.0, move || -> View {
                Banner::new(severity, "t").into()
            });
            ui.widgets[&tagged(&ui, tags::BANNER)[0]].border_color
        })
        .collect();
        assert_eq!(colors[2], border, "{name}");
        for (i, a) in colors.iter().enumerate() {
            for b in &colors[i + 1..] {
                assert_ne!(a, b, "{name}: severities differ");
            }
        }
    }
}

#[test]
fn a_banner_is_on_the_spacing_scale() {
    for (name, theme) in IDIOMS {
        let theme = theme();
        let ui = run(theme.clone(), 480.0, 200.0, || {
            Banner::new(Severity::Info, "Update available").into()
        });
        let banner = ui.absolute_frame(tagged(&ui, tags::BANNER)[0]);
        let title = frame_of(&ui, "Update available");
        assert_eq!(
            title.x - banner.x,
            theme.layout.row_inset_horizontal,
            "{name}"
        );
        assert_eq!(
            title.y - banner.y,
            theme.layout.row_inset_vertical,
            "{name}"
        );
        spacing_on_scale(&ui, &theme).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

#[test]
fn a_progress_view_is_inline_or_labelled() {
    let done = signal(0.25);
    let mut ui = run(super::macos(), 400.0, 200.0, move || {
        Column::new()
            // Plain data: a signal.
            .child(ProgressView::new(done))
            // The Rust adapters.
            .child(
                ProgressView::tracking(move || done.get())
                    .label("Downloading")
                    .value_label_with(move || format!("{:.0}%", done.get() * 100.0)),
            )
            .child(ProgressView::indeterminate().label("Connecting"))
            .into()
    });
    let bars: Vec<_> = {
        let mut bars: Vec<_> = ui
            .widgets
            .iter()
            .filter(|(_, w)| w.kind == WidgetKind::ProgressBar)
            .map(|(id, w)| (w.order, *id))
            .collect();
        bars.sort();
        bars.into_iter().map(|(_, id)| id).collect()
    };
    assert_eq!(bars.len(), 3);
    assert_eq!(ui.widgets[&bars[0]].value, 0.25);
    assert_eq!(
        ui.widgets[&bars[1]].a11y_label.as_deref(),
        Some("Downloading")
    );
    assert!(ui.widgets[&bars[2]].indeterminate);
    assert!(ui.has_text("25%"));
    let label = frame_of(&ui, "Downloading");
    let bar = ui.absolute_frame(bars[1]);
    assert_eq!(
        bar.y - (label.y + label.height),
        super::macos().layout.related
    );
    done.set(0.5);
    ui.flush();
    assert!(ui.has_text("50%"));
    assert_eq!(ui.widgets[&bars[1]].value, 0.5);
    let tree = ui.a11y_tree();
    assert!(
        tree.contains(r#"progress "Connecting" value=indeterminate"#),
        "{tree}"
    );
}

/// R5-W9: under Fluent a banner is WinUI's InfoBar: the severity's glyph at
/// the leading edge (a different drawing per severity, so they stay apart
/// in high contrast, where every severity colour is the text colour), the
/// card stroke as its border, and a close glyph named by the dismiss title.
#[test]
fn a_fluent_banner_is_an_info_bar() {
    use crate::theme::{Color, ColorToken as T, Contrast};
    let group_border = crate::protocol::Rgba::rgb(9, 8, 7);
    for contrast in [Contrast::Standard, Contrast::High] {
        let theme = Theme::fluent()
            .with_contrast(contrast)
            .with_color(T::GroupBorder, Color::Rgba(group_border));
        let mut paths = Vec::new();
        for severity in [
            Severity::Info,
            Severity::Success,
            Severity::Warning,
            Severity::Error,
        ] {
            let open = signal(true);
            let mut ui = run(theme.clone(), 480.0, 200.0, move || -> View {
                crate::view::show(
                    move || open.get(),
                    move || {
                        Banner::new(severity, "Title")
                            .message("The message.")
                            .test_id("b")
                            .on_dismiss(move || open.set(false))
                            .into()
                    },
                )
            });
            let what = format!("{contrast:?} {severity:?}");
            let banner = tagged(&ui, tags::BANNER)[0];
            let icon = tagged(&ui, tags::BANNER_ICON);
            assert_eq!(icon.len(), 1, "{what}");
            let glyph = ui
                .widgets
                .iter()
                .find(|(id, w)| {
                    w.path.is_some() && {
                        let f = ui.absolute_frame(**id);
                        let i = ui.absolute_frame(icon[0]);
                        f.x >= i.x && f.y >= i.y && f.x < i.x + i.width.max(1.0)
                    }
                })
                .map(|(_, w)| w.path.clone())
                .expect("the glyph's drawing");
            paths.push(glyph);
            let title = frame_of(&ui, "Title");
            assert!(ui.absolute_frame(icon[0]).x < title.x, "{what}: leads");
            if contrast == Contrast::Standard {
                assert_eq!(
                    ui.widgets[&banner].border_color,
                    Some(group_border),
                    "{what}: the card stroke"
                );
            }
            assert!(
                !ui.has_text("Dismiss"),
                "{what}: a glyph, not a titled button"
            );
            let close = ui.find_by_test_id("b.dismiss").expect("the close glyph");
            assert_eq!(ui.widgets[&close].a11y_label.as_deref(), Some("Dismiss"));
            ui.click_id(close);
            assert!(!ui.has_text("Title"), "{what}: dismissed");
        }
        for (i, a) in paths.iter().enumerate() {
            for b in &paths[i + 1..] {
                assert_ne!(a, b, "{contrast:?}: each severity has its own glyph");
            }
        }
    }
}

/// The standard anatomy is unchanged: no glyph unless the app gives one,
/// and a titled dismiss button.
#[test]
fn a_standard_banner_keeps_its_titled_dismiss_button() {
    for theme in [Theme::macos(), Theme::adwaita()] {
        let ui = run(theme, 480.0, 200.0, || -> View {
            Banner::new(Severity::Warning, "Title")
                .test_id("b")
                .on_dismiss(|| {})
                .into()
        });
        assert!(tagged(&ui, tags::BANNER_ICON).is_empty());
        let close = ui.find_by_test_id("b.dismiss").expect("the dismiss button");
        assert_eq!(ui.widgets[&close].text, "Dismiss");
    }
}

/// An InfoBar's colour and glyph are hidden from assistive technology, so
/// its severity is the group's description: an Error banner and an Info
/// banner with the same title read differently, and an app's own label
/// replaces the English name (review r1 #7).
#[test]
fn an_info_bars_severity_reaches_accessibility() {
    let tree = |severity: Severity, label: Option<&'static str>| {
        let ui = run(Theme::fluent(), 480.0, 200.0, move || -> View {
            let banner = Banner::new(severity, "Sync paused");
            match label {
                Some(l) => banner.severity_label(l).into(),
                None => banner.into(),
            }
        });
        ui.a11y_tree()
    };
    let (error, info) = (tree(Severity::Error, None), tree(Severity::Info, None));
    assert_ne!(error, info);
    assert!(error.contains("Error"), "{error}");
    assert!(info.contains("Information"), "{info}");
    let own = tree(Severity::Error, Some("Fehler"));
    assert!(own.contains("Fehler") && !own.contains("Error"), "{own}");
}

/// A banner follows a kit switched at run time (the theme playground's):
/// the InfoBar under Fluent, the standard banner after (review r1 minor).
#[test]
fn a_banner_follows_a_live_kit_switch() {
    use crate::theme::ThemeScope;
    let theme = signal(Theme::fluent());
    let mut ui = run(Theme::fluent(), 480.0, 200.0, move || -> View {
        ThemeScope::new(theme, Banner::new(Severity::Warning, "Offline")).into()
    });
    assert_eq!(tagged(&ui, tags::BANNER_ICON).len(), 1, "an InfoBar");
    theme.set(Theme::aluminium());
    ui.flush();
    assert_eq!(tagged(&ui, tags::BANNER).len(), 1);
    assert!(
        tagged(&ui, tags::BANNER_ICON).is_empty(),
        "the standard banner"
    );
    theme.set(Theme::fluent());
    ui.flush();
    assert_eq!(tagged(&ui, tags::BANNER_ICON).len(), 1, "an InfoBar again");
}
