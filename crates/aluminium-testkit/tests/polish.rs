//! The polish assertions (`aluminium_testkit::polish`, `DESIGN_SYSTEM.md`
//! §9.1), headless, under each of the three platform presets.
//!
//! * The reference scenes pass every assertion under every preset, except
//!   for the findings listed in [`KNOWN`], which must each still occur
//!   exactly (a fixed finding fails until its line is deleted, like an
//!   unexpected pass in the conformance lists).
//! * Each seeded fault fails its assertion under every preset, and only
//!   adds violations of that assertion.

use aluminium_core::theme::ColorToken;
use aluminium_core::{Appearance, Theme, View, WidgetKind};
use aluminium_testkit::polish::{
    self, mount, scenes, scenes::Fault, theme_contrast_with, Preset, PresetMetrics, Violation,
};

fn scene(name: &str) -> Box<dyn Fn(Fault) -> Box<dyn Fn() -> View>> {
    match name {
        "settings" => Box::new(|f| Box::new(scenes::settings(f))),
        "confirm" => Box::new(|f| Box::new(scenes::confirm(f))),
        "stack" => Box::new(|f| Box::new(scenes::stack(f))),
        "grouped" => Box::new(|f| Box::new(scenes::grouped(f))),
        "content_stacked" => Box::new(|f| Box::new(scenes::content_stacked(f))),
        "content_grouped" => Box::new(|f| Box::new(scenes::content_grouped(f))),
        other => panic!("no scene {other}"),
    }
}

const SCENES: [&str; 6] = [
    "settings",
    "confirm",
    "stack",
    "grouped",
    "content_stacked",
    "content_grouped",
];

/// Run every assertion on a scene.
fn check(preset: Preset, name: &str, fault: Fault) -> Vec<Violation> {
    let build = scene(name);
    let content = std::rc::Rc::new(build(fault));
    polish::check_scene(preset, scenes::SIZE, move || content())
}

/// Findings the reference scenes produce today: `(preset, scene,
/// assertion, a substring of the message)`, each with its reason and
/// owner. Each must match exactly one violation.
const KNOWN: &[(&str, &str, &str, &str)] = &[
    // The core's default (AppKit) metrics make a check box row one line
    // tall: 19pt at the 13pt body font, against macOS's 20pt minimum hit
    // target (DESIGN_SYSTEM.md §6.1, recalled, not measured). Either the
    // measured metrics (WS-4 Phase D) or the measured target (WS-9) moves.
    (
        "macos",
        "settings",
        "hit_targets",
        "\"Send me product news\"",
    ),
    ("macos", "stack", "hit_targets", "\"Show previews\""),
    // Secondary text uses `ColorToken::SecondaryLabel` (B5), which
    // `Theme::system()` maps to the system secondary label colour; its
    // static stand-in (macOS's, black at 50%) is 3.84:1 on the window
    // background, under WCAG AA's 4.5:1. Natively the backend resolves the
    // real colour, which on macOS is the same. WS-9 Phase C (presets) /
    // WS-2.
    (
        "macos",
        "settings",
        "contrast",
        "\"Your address is never shown",
    ),
    (
        "windows",
        "settings",
        "contrast",
        "\"Your address is never shown",
    ),
    (
        "gnome",
        "settings",
        "contrast",
        "\"Your address is never shown",
    ),
];

fn assert_matches_known(preset: Preset, name: &str, violations: &[Violation]) {
    let known: Vec<&(&str, &str, &str, &str)> = KNOWN
        .iter()
        .filter(|(p, s, _, _)| *p == preset.name() && *s == name)
        .collect();
    let mut unexplained = Vec::new();
    let mut matched = vec![0usize; known.len()];
    for v in violations {
        let hit = known
            .iter()
            .position(|(_, _, a, text)| v.assertion == *a && v.message.contains(text));
        match hit {
            Some(i) => matched[i] += 1,
            None => unexplained.push(v.to_string()),
        }
    }
    assert!(
        unexplained.is_empty(),
        "{preset} {name}: unexpected violations:\n{}",
        unexplained.join("\n")
    );
    for (k, n) in known.iter().zip(&matched) {
        assert_eq!(
            *n, 1,
            "{preset} {name}: the known finding {k:?} occurred {n} times (fixed? delete its line)"
        );
    }
}

#[test]
fn the_reference_scenes_pass_every_assertion_under_every_preset() {
    for preset in Preset::ALL {
        for name in SCENES {
            let violations = check(preset, name, Fault::None);
            assert_matches_known(preset, name, &violations);
        }
    }
}

/// Each fault, the scene it is seeded in, and the assertion that must
/// catch it.
const FAULTS: [(Fault, &str, &str); 13] = [
    (Fault::OffScaleGap(7), "settings", "spacing_on_scale"),
    (Fault::OffScaleGap(10), "settings", "spacing_on_scale"),
    (Fault::LiteralMargin, "settings", "window_margin"),
    (Fault::MisalignedLabel, "settings", "form_columns_align"),
    (Fault::MisalignedRowLabel, "grouped", "form_columns_align"),
    (Fault::IndentedItem, "stack", "leading_edges_align"),
    (Fault::NarrowLabel, "settings", "no_clipped_text"),
    (Fault::TinyButton, "confirm", "hit_targets"),
    (Fault::SwappedButtons, "confirm", "button_order"),
    (Fault::NoCancel, "confirm", "button_order"),
    (Fault::FaintText, "settings", "contrast"),
    // The faults of WS-10A's local assertions (#28), on scenes built and
    // tagged as its content components are.
    (
        Fault::StackedControlOffset,
        "content_stacked",
        "form_columns_align",
    ),
    (Fault::OffScaleInset, "content_grouped", "spacing_on_scale"),
];

#[test]
fn every_seeded_fault_fails_its_assertion_under_every_preset() {
    for preset in Preset::ALL {
        for (fault, name, assertion) in FAULTS {
            let before = check(preset, name, Fault::None);
            let after = check(preset, name, fault);
            // Known findings move with the frames the fault moves, so they
            // are compared by what they are, not by their message.
            let is_known = |v: &Violation| {
                KNOWN.iter().any(|(p, s, a, text)| {
                    *p == preset.name()
                        && *s == name
                        && v.assertion == *a
                        && v.message.contains(text)
                })
            };
            let new: Vec<&Violation> = after
                .iter()
                .filter(|v| !before.contains(v) && !is_known(v))
                .collect();
            assert!(
                new.iter().any(|v| v.assertion == assertion),
                "{preset} {name}: {fault:?} was not caught by {assertion}; new violations: {new:#?}"
            );
            // The fault shows up as its own assertion's failure, plus at
            // most the knock-on effects it has by construction: a moved
            // label also moves a gap, a narrow title also leaves a ragged
            // margin, a tiny button is also clipped.
            let allowed: &[&str] = match fault {
                Fault::MisalignedLabel | Fault::IndentedItem | Fault::MisalignedRowLabel => {
                    &["spacing_on_scale"]
                }
                Fault::TinyButton => &["no_clipped_text"],
                Fault::LiteralMargin => &["spacing_on_scale"],
                _ => &[],
            };
            for v in &new {
                assert!(
                    v.assertion == assertion || allowed.contains(&v.assertion),
                    "{preset} {name}: {fault:?} also failed {v}"
                );
            }
        }
    }
}

/// The acceptance case of WS-7 Phase D, already headless: a form label
/// misaligned by 2pt fails `form_columns_align` and nothing else is needed
/// to see it.
#[test]
fn a_two_point_label_misalignment_is_reported_with_both_edges() {
    for preset in Preset::ALL {
        let content = scenes::settings(Fault::MisalignedLabel);
        let layout = mount(preset, scenes::SIZE, content);
        let v = polish::form_columns_align(&layout);
        let third = layout
            .nodes
            .iter()
            .filter(|n| n.has_tag("form.control", "prefs"))
            .nth(2)
            .expect("three form controls");
        let third = format!("TextInput #{}", third.id.0);
        // The control beside the label moves with it. Under the macOS
        // idiom labels are trailing-aligned, so the label's text edge moves
        // too; leading-aligned labels keep their text edge.
        let trailing = preset == Preset::MacOS;
        assert_eq!(v.len(), if trailing { 2 } else { 1 }, "{preset}: {v:#?}");
        let control = v.last().unwrap();
        assert!(
            control.message.contains("controls' leading edges") && control.message.contains(&third),
            "{control}"
        );
        if trailing {
            assert!(
                v[0].message.contains("text edges") && v[0].message.contains("\"Website\""),
                "{}",
                v[0]
            );
        }
    }
}

#[test]
fn pixel_grid_catches_an_edge_between_device_pixels() {
    for scale in polish::PIXEL_GRID_SCALES {
        let options = polish::MountOptions::new(Preset::MacOS, scenes::SIZE).scale(scale);
        let mut layout = polish::mount_with(options, scenes::stack(Fault::None));
        assert_eq!(polish::pixel_grid(&layout), [], "at {scale}x");
        // A frame the core would never produce: off the grid by a third of
        // a device pixel.
        let node = layout
            .nodes
            .iter_mut()
            .find(|n| n.kind == WidgetKind::Button)
            .expect("a button");
        node.frame.x += 1.0 / (3.0 * scale);
        let v = polish::pixel_grid(&layout);
        assert!(
            v.iter().any(|v| v.message.contains("x edge"))
                && v.iter().any(|v| v.message.contains("right edge")),
            "at {scale}x: {v:#?}"
        );
    }
}

#[test]
fn window_margin_matches_each_preset_exactly() {
    for preset in Preset::ALL {
        let layout = mount(preset, scenes::SIZE, scenes::settings(Fault::None));
        let margin = preset.layout_metrics().window_margin;
        let title = layout
            .nodes
            .iter()
            .find(|n| n.text == "Account")
            .expect("the title");
        let edge = title.alignment_rect();
        assert_eq!((edge.x, edge.y), (margin, margin), "{preset}");
        assert_eq!(polish::window_margin(&layout), [], "{preset}");
    }
}

#[test]
fn button_order_follows_each_idiom() {
    // Windows puts the default first; macOS and GNOME put it last.
    for (preset, default_first) in [
        (Preset::MacOS, false),
        (Preset::Windows, true),
        (Preset::Gnome, false),
    ] {
        let layout = mount(preset, scenes::SIZE, scenes::confirm(Fault::None));
        let mut buttons: Vec<_> = layout
            .nodes
            .iter()
            .filter(|n| n.kind == WidgetKind::Button)
            .collect();
        buttons.sort_by(|a, b| a.frame.x.total_cmp(&b.frame.x));
        let first = buttons[0].text.as_str();
        assert_eq!(first == "Delete Draft", default_first, "{preset}");
        assert_eq!(polish::button_order(&layout), [], "{preset}");
    }
}

/// `contrast` over the token pairs of every built-in theme, under each
/// platform's real preset (WS-9C's `Theme::macos`, `Theme::fluent`,
/// `Theme::adwaita`), in light and dark and with "increase contrast" on
/// and off. The Aluminium theme passes everywhere. The presets' findings
/// are listed exactly: system colours resolve to the core's static
/// stand-ins (macOS's values) headless, which the backends replace with
/// the real ones natively, and Adwaita's dimmed secondary text is its own
/// palette's. Owner: WS-9C.
#[test]
fn theme_contrast_of_the_built_in_themes() {
    use ColorToken::{Accent, ControlBackground, OnAccent, SecondaryLabel, WindowBackground};
    type Finding = (&'static str, Appearance, bool, ColorToken, ColorToken);
    const L: Appearance = Appearance::Light;
    const D: Appearance = Appearance::Dark;
    let known: &[Finding] = &[
        ("macOS", L, false, SecondaryLabel, WindowBackground),
        ("macOS", L, false, SecondaryLabel, ControlBackground),
        ("macOS", L, false, OnAccent, Accent),
        ("macOS", L, true, SecondaryLabel, WindowBackground),
        ("macOS", L, true, SecondaryLabel, ControlBackground),
        ("macOS", L, true, OnAccent, Accent),
        ("macOS", D, false, OnAccent, Accent),
        ("macOS", D, true, OnAccent, Accent),
        ("Fluent", L, false, SecondaryLabel, WindowBackground),
        ("Fluent", L, false, SecondaryLabel, ControlBackground),
        ("Fluent", L, false, OnAccent, Accent),
        ("Fluent", L, true, SecondaryLabel, WindowBackground),
        ("Fluent", L, true, SecondaryLabel, ControlBackground),
        ("Fluent", L, true, OnAccent, Accent),
        ("Fluent", D, false, OnAccent, Accent),
        ("Adwaita", L, false, SecondaryLabel, WindowBackground),
        ("Adwaita", L, false, SecondaryLabel, ControlBackground),
        ("Adwaita", L, false, OnAccent, Accent),
        ("Adwaita", L, true, OnAccent, Accent),
        ("Adwaita", D, false, OnAccent, Accent),
        ("Adwaita", D, true, OnAccent, Accent),
    ];
    for preset in Preset::ALL {
        let metrics = PresetMetrics::new(preset);
        let theme = preset.theme();
        for appearance in [L, D] {
            for high in [false, true] {
                let aluminium =
                    theme_contrast_with(&Theme::aluminium(), &metrics, appearance, high);
                assert_eq!(aluminium, [], "{preset} {appearance:?} high={high}");
                let v = theme_contrast_with(&theme, &metrics, appearance, high);
                let expected: Vec<_> = known
                    .iter()
                    .filter(|k| k.0 == theme.name && k.1 == appearance && k.2 == high)
                    .collect();
                assert_eq!(
                    v.len(),
                    expected.len(),
                    "{preset} {appearance:?} high={high}: {v:#?}"
                );
                for (_, _, _, text, background) in expected {
                    assert!(
                        v.iter().any(|v| v.message.contains(&format!("{text:?} "))
                            && v.message.contains(&format!("on {background:?} "))),
                        "{preset} {appearance:?} high={high}: {text:?} on {background:?} \
                         not reported: {v:#?}"
                    );
                }
            }
        }
    }
}

/// The presets are WS-9C's real themes on every host, not the host's
/// system theme with another layout table.
#[test]
fn each_preset_is_its_platforms_design_system() {
    use aluminium_core::Platform;
    let cases = [
        (Preset::MacOS, "macOS", Platform::MacOS),
        (Preset::Windows, "Fluent", Platform::Windows),
        (Preset::Gnome, "Adwaita", Platform::Linux),
    ];
    for (preset, name, platform) in cases {
        let theme = preset.theme();
        assert_eq!(theme.name, name);
        assert_eq!(theme.native_palette, Some(platform), "{preset}");
    }
}

/// A theme whose high-contrast override breaks contrast is caught: the
/// check resolves with "increase contrast" on.
#[test]
fn a_broken_high_contrast_override_fails() {
    let metrics = PresetMetrics::new(Preset::MacOS);
    let broken = Theme::aluminium()
        .with_high_contrast_color(ColorToken::Label, aluminium_core::Rgba::rgb(200, 200, 200));
    assert_eq!(
        theme_contrast_with(&broken, &metrics, Appearance::Light, false),
        []
    );
    let v = theme_contrast_with(&broken, &metrics, Appearance::Light, true);
    assert!(
        v.iter()
            .any(|v| v.message.contains("high contrast") && v.message.contains("Label ")),
        "{v:#?}"
    );
}

/// Text at 200% reflows the scenes without clipping: the label column of
/// the settings form is measured at the body font in scope.
#[test]
fn the_scenes_hold_at_200_percent_text() {
    for preset in Preset::ALL {
        for name in SCENES {
            let build = scene(name);
            let content = std::rc::Rc::new(build(Fault::None));
            let options = polish::MountOptions::new(preset, scenes::SIZE).text_scale(2.0);
            let layout = polish::mount_with(options, move || content());
            assert_eq!(polish::no_clipped_text(&layout), [], "{preset} {name}");
        }
    }
}

#[test]
fn tags_parse_from_test_identifiers() {
    use polish::Tag;
    let tags = Tag::parse_all("page.content form.label:account plain");
    assert_eq!(tags.len(), 2);
    assert_eq!(
        (tags[0].name.as_str(), tags[0].group.as_str()),
        ("page.content", "")
    );
    assert_eq!(
        (tags[1].name.as_str(), tags[1].group.as_str()),
        ("form.label", "account")
    );
    assert_eq!(tags[1].component(), "form");
    assert!(Tag::parse_all("name").is_empty());
    assert!(Tag::parse_all(".x a.").is_empty());
    // The content components' bare container tags (WS-10A, #28).
    let containers = Tag::parse_all("group list banner groups");
    let names: Vec<&str> = containers.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(names, ["group", "list", "banner"]);
    assert_eq!(containers[0].component(), "group");
    assert_eq!(
        polish::tag("dialog.button", "confirm"),
        "dialog.button:confirm"
    );
}

/// A fixed gap wider than every spacing value is still a gap: only one
/// that follows the window (a `Spacer`) is flexible space.
#[test]
fn a_fixed_gap_wider_than_the_scale_is_off_the_scale() {
    use aluminium_core::{Column, Spacer, Text};
    for preset in Preset::ALL {
        let fixed = mount(preset, (480.0, 360.0), || {
            Column::new()
                .gap(73.0)
                .child(Text::new("One").test_id("page.content"))
                .child(Text::new("Two").test_id("page.content"))
                .into()
        });
        let v = polish::spacing_on_scale(&fixed);
        assert!(
            v.iter().any(|v| v.message.contains("vertical gap of 73")),
            "{preset}: {v:#?}"
        );
        let flexible = mount(preset, (480.0, 360.0), || {
            Column::new()
                .child(Text::new("One").test_id("page.content"))
                .child(Spacer::new())
                .child(Text::new("Two").test_id("page.content"))
                .into()
        });
        assert_eq!(polish::spacing_on_scale(&flexible), [], "{preset}");
    }
}

/// A scrolling page taller than its window ends its margin at the bottom
/// of the scrollable content, not of the window.
#[test]
fn a_scrolling_page_taller_than_the_window_keeps_its_margin() {
    use aluminium_core::components::Page;
    use aluminium_core::Text;
    for preset in Preset::ALL {
        let layout = mount(preset, (480.0, 160.0), || {
            let mut page = Page::new();
            for i in 0..25 {
                page = page.child(Text::new(format!("Line {i}")).test_id("page.content"));
            }
            page.into()
        });
        assert_eq!(polish::window_margin(&layout), [], "{preset}");
    }
}

/// A dark mount resolves the view's own colours dark: the model reports the
/// window's appearance to the core, as a backend does.
#[test]
fn a_dark_mount_resolves_the_views_colours_dark() {
    use aluminium_core::components::Page;
    use aluminium_core::Text;
    for preset in Preset::ALL {
        let layout = polish::mount_with(
            polish::MountOptions::new(preset, (320.0, 200.0)).appearance(Appearance::Dark),
            || {
                Page::new()
                    .child(Text::new("Secondary").color(ColorToken::SecondaryLabel))
                    .into()
            },
        );
        let node = layout
            .nodes
            .iter()
            .find(|n| n.text == "Secondary")
            .expect("the label");
        let want = layout.token(ColorToken::SecondaryLabel);
        assert_eq!(layout.text_color(node), want, "{preset}");
    }
}
