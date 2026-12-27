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
use aluminium_core::{Appearance, Space, Theme, View, WidgetKind};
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
        "content_columns" => Box::new(|f| Box::new(scenes::content_columns(f))),
        "metrics" => Box::new(|f| Box::new(scenes::metrics(f))),
        "commands" => Box::new(|f| Box::new(scenes::commands(f))),
        other => panic!("no scene {other}"),
    }
}

const SCENES: [&str; 9] = [
    "settings",
    "confirm",
    "stack",
    "grouped",
    "content_stacked",
    "content_grouped",
    "content_columns",
    "metrics",
    "commands",
];

/// How a scene is mounted: the commands scene brings its menu bar, toolbar
/// and declared commands.
fn options(preset: Preset, name: &str, fault: Fault) -> polish::MountOptions {
    let options = polish::MountOptions::new(preset, scenes::SIZE);
    if name == "commands" {
        scenes::commands_options(fault, options)
    } else {
        options
    }
}

/// Run every assertion on a scene.
fn check(preset: Preset, name: &str, fault: Fault) -> Vec<Violation> {
    let build = scene(name);
    let content = std::rc::Rc::new(build(fault));
    polish::check_scene_with(options(preset, name, fault), move || content())
}

/// Findings the reference scenes produce today: `(preset, scene,
/// assertion, a substring of the message)`, each with its reason and
/// owner. Each must match exactly one violation.
const KNOWN: &[(&str, &str, &str, &str)] = &[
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
const FAULTS: [(Fault, &str, &str); 21] = [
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
    // The rest of WS-10A's local checks
    // (`aluminium-core/src/components/content/tests/polish.rs`), one fault
    // per test there.
    (
        Fault::StackedLabelOffset,
        "content_stacked",
        "form_columns_align",
    ),
    (Fault::SqueezedLabel, "settings", "no_clipped_text"),
    (Fault::OffScaleHorizontalGap, "settings", "spacing_on_scale"),
    (Fault::WordWiderThanWrap, "settings", "no_clipped_text"),
    (Fault::ShiftedColumnLabel, "settings", "form_columns_align"),
    // WS-7 Phase D's assertions.
    (Fault::MisalignedBaseline, "settings", "baselines_align"),
    (
        Fault::OffPlatformMetric,
        "metrics",
        "metric_matches_platform",
    ),
    (
        Fault::UnreachableCommand,
        "commands",
        "command_reachability",
    ),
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
        // WS-9 Phase D: the top is the block margin.
        let block = preset.layout_metrics().window_margin_block;
        let title = layout
            .nodes
            .iter()
            .find(|n| n.text == "Account")
            .expect("the title");
        let edge = title.alignment_rect();
        assert_eq!((edge.x, edge.y), (margin, block), "{preset}");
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
/// and off, through the core's `Theme::contrast_report` (no parallel
/// table). Every preset and the Aluminium theme pass: the presets'
/// below-minimum pairs are exactly the documented native exceptions, each
/// waived (and listed here, so a new one or a fixed one shows), and each
/// still names its exception and reason. Owner of the exceptions: WS-9C.
#[test]
fn theme_contrast_of_the_built_in_themes() {
    use ColorToken::{
        Accent, AccentText, ControlBackground, GroupBackground, Link, OnAccent, Placeholder,
        SecondaryLabel, WindowBackground,
    };
    type Waived = (Preset, Appearance, bool, ColorToken, ColorToken);
    const L: Appearance = Appearance::Light;
    const D: Appearance = Appearance::Dark;
    const MAC: Preset = Preset::MacOS;
    const GNOME: Preset = Preset::Gnome;
    let waived: &[Waived] = &[
        (MAC, L, false, SecondaryLabel, WindowBackground),
        (MAC, L, false, SecondaryLabel, ControlBackground),
        (MAC, L, false, SecondaryLabel, GroupBackground),
        (MAC, L, false, Link, WindowBackground),
        (MAC, L, false, OnAccent, Accent),
        (MAC, L, true, OnAccent, Accent),
        (MAC, D, false, OnAccent, Accent),
        (MAC, D, true, OnAccent, Accent),
        // WS-9D: AccentText is macOS's controlAccentColor, as AppKit
        // draws accent-coloured text (accepted by the coordinator).
        (MAC, L, false, AccentText, WindowBackground),
        (MAC, L, false, AccentText, ControlBackground),
        (MAC, L, false, AccentText, GroupBackground),
        (MAC, L, true, AccentText, WindowBackground),
        (MAC, L, true, AccentText, ControlBackground),
        (MAC, L, true, AccentText, GroupBackground),
        (MAC, D, false, AccentText, WindowBackground),
        (MAC, D, false, AccentText, GroupBackground),
        (MAC, D, true, AccentText, WindowBackground),
        (MAC, D, true, AccentText, GroupBackground),
        // Wave 5 R5-W19: placeholder text on its field, AppKit's and
        // libadwaita's own placeholder colours.
        (MAC, L, false, Placeholder, ControlBackground),
        (MAC, D, false, Placeholder, ControlBackground),
        (GNOME, L, false, Placeholder, ControlBackground),
        (GNOME, L, false, SecondaryLabel, WindowBackground),
        (GNOME, L, false, SecondaryLabel, ControlBackground),
        (GNOME, L, false, SecondaryLabel, GroupBackground),
        (GNOME, L, false, OnAccent, Accent),
        (GNOME, L, true, OnAccent, Accent),
        (GNOME, D, false, OnAccent, Accent),
        (GNOME, D, true, OnAccent, Accent),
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
                assert_eq!(v, [], "{preset} {appearance:?} high={high}");
                let exceptions =
                    polish::theme_contrast_exceptions(&theme, &metrics, appearance, high);
                let mut have: Vec<(ColorToken, ColorToken)> = exceptions
                    .iter()
                    .map(|i| {
                        let e = i
                            .native_exception
                            .expect("a waived pair names its exception");
                        assert!(!e.reason.is_empty(), "{e:?}");
                        assert!(i.ratio < i.minimum, "{i}");
                        (i.foreground, i.background)
                    })
                    .collect();
                let mut want: Vec<(ColorToken, ColorToken)> = waived
                    .iter()
                    .filter(|w| w.0 == preset && w.1 == appearance && w.2 == high)
                    .map(|w| (w.3, w.4))
                    .collect();
                have.sort_by_key(|p| format!("{p:?}"));
                want.sort_by_key(|p| format!("{p:?}"));
                assert_eq!(have, want, "{preset} {appearance:?} high={high}");
            }
        }
    }
}

/// The coordinator's ruling, through `contrast_issues`: a native exception
/// holds only for the platform's own preset with its colours unchanged.
/// macOS's preset checked as if on Linux, or with its window background
/// edited, fails where the untouched preset on macOS passes; and a pair the
/// old six-pair table never checked (a focus ring, non-text at 3:1) is
/// caught.
#[test]
fn theme_contrast_waives_only_a_platforms_own_unchanged_preset() {
    let mac = PresetMetrics::new(Preset::MacOS);
    let linux = PresetMetrics::new(Preset::Gnome);
    let light = Appearance::Light;
    assert_eq!(theme_contrast_with(&Theme::macos(), &mac, light, false), []);
    let elsewhere = theme_contrast_with(&Theme::macos(), &linux, light, false);
    assert!(
        elsewhere
            .iter()
            .any(|v| v.message.contains("SecondaryLabel on WindowBackground")),
        "{elsewhere:#?}"
    );
    let edited = Theme::macos().with_color(
        ColorToken::WindowBackground,
        aluminium_core::Rgba::rgb(0, 0, 0),
    );
    let v = theme_contrast_with(&edited, &mac, light, false);
    assert!(
        v.iter()
            .any(|v| v.message.contains("SecondaryLabel on GroupBackground")),
        "{v:#?}"
    );
    let ring = Theme::aluminium().with_color(
        ColorToken::FocusRing,
        aluminium_core::Rgba::rgb(250, 250, 250),
    );
    let v = theme_contrast_with(&ring, &mac, light, false);
    assert!(
        v.iter()
            .any(|v| v.assertion == "contrast"
                && v.message.contains("FocusRing on WindowBackground")),
        "{v:#?}"
    );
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

/// WS-10A's `a_misaligned_column_label_fails_form_columns_align` on the
/// real `Form` (`FormStyle::Columns`), whose tags come from `.polish_tag`:
/// the tags are read, the clean form passes, and one label moved 2pt off
/// the label column (its field left where it is) fails.
#[test]
fn a_real_column_forms_label_moved_off_the_column_fails() {
    for preset in Preset::ALL {
        let mut layout = mount(preset, scenes::SIZE, scenes::content_columns(Fault::None));
        let labels = layout.tagged("form.label", "").len();
        assert_eq!(labels, 3, "{preset}: the polish tags are read");
        assert_eq!(polish::form_columns_align(&layout), [], "{preset}");
        let name = layout
            .nodes
            .iter_mut()
            .find(|n| n.visible && n.text == "Name")
            .expect("the Name label");
        name.frame.x -= 2.0;
        let v = polish::form_columns_align(&layout);
        assert!(
            v.iter().any(|v| v.message.contains("\"Name\"")),
            "{preset}: {v:#?}"
        );
    }
}

/// WS-10A's `a_word_wider_than_its_wrapped_frame_fails_no_clipped_text`,
/// exactly: a wrapped label whose frame is made 2pt wide and very tall
/// still clips its words.
#[test]
fn a_word_wider_than_a_tall_wrapped_frame_is_clipped() {
    for preset in Preset::ALL {
        let mut layout = mount(preset, scenes::SIZE, scenes::settings(Fault::None));
        let help = layout
            .nodes
            .iter_mut()
            .find(|n| n.wrap && n.text.starts_with("Your address"))
            .expect("the help text");
        help.frame.width = 2.0;
        help.frame.height = 10_000.0;
        let v = polish::no_clipped_text(&layout);
        assert!(
            v.iter().any(|v| v.message.contains("the word")),
            "{preset}: {v:#?}"
        );
    }
}

/// `baselines_align` holds within one device pixel and no closer: the
/// clean settings form shares baselines, a label moved by a whole device
/// pixel passes, one moved by a pixel and a half fails, at 1x and 2x.
#[test]
fn baselines_align_allows_one_device_pixel() {
    for preset in Preset::ALL {
        for scale in [1.0, 2.0] {
            let options = polish::MountOptions::new(preset, scenes::SIZE).scale(scale);
            let layout = polish::mount_with(options, scenes::settings(Fault::None));
            assert_eq!(polish::baselines_align(&layout), [], "{preset} {scale}x");
            let shifted = |by: f32| {
                let mut l = layout.clone();
                let label = l
                    .nodes
                    .iter_mut()
                    .find(|n| n.text == "Email address")
                    .expect("a label");
                label.frame.y += by / scale;
                polish::baselines_align(&l)
            };
            assert_eq!(shifted(1.0), [], "{preset} {scale}x: one pixel");
            assert_eq!(
                shifted(1.5).len(),
                1,
                "{preset} {scale}x: a pixel and a half"
            );
        }
    }
}

/// A native readback wins over the metrics: a baseline the backend
/// reports 3pt lower fails, though the frames are unchanged.
#[test]
fn baselines_align_reads_a_native_baseline() {
    let mut layout = mount(Preset::MacOS, scenes::SIZE, scenes::settings(Fault::None));
    let field = layout
        .nodes
        .iter_mut()
        .find(|n| n.kind == WidgetKind::TextInput)
        .expect("a field");
    field.native_first_baseline = Some(field.first_baseline().unwrap() + 3.0);
    assert_eq!(polish::baselines_align(&layout).len(), 1);
}

/// `command_reachability` follows the idiom: a command whose only entry is
/// a macOS-only role item (Hide) is reachable under the macOS idiom and
/// unreachable under Windows' and GNOME's, whose backends leave the item
/// out; a declared shortcut nothing binds fails everywhere.
#[test]
fn command_reachability_follows_the_idiom() {
    use aluminium_core::{Menu, MenuBar, MenuItem, MenuRole, Shortcut};
    use polish::Command;
    for preset in Preset::ALL {
        let options = polish::MountOptions::new(preset, scenes::SIZE)
            .menu_bar(|| MenuBar::new().menu(Menu::new("App").item(MenuItem::role(MenuRole::Hide))))
            .commands([Command {
                shortcut: None,
                ..Command::role(MenuRole::Hide)
            }]);
        let layout = polish::mount_with(options, scenes::stack(Fault::None));
        let v = polish::command_reachability(&layout);
        if preset == Preset::MacOS {
            assert_eq!(v, [], "{preset}");
        } else {
            assert!(
                v.len() == 1 && v[0].message.contains("macOS-only role"),
                "{preset}: {v:#?}"
            );
        }
        let options = polish::MountOptions::new(preset, scenes::SIZE)
            .toolbar(|| {
                aluminium_core::Toolbar::new().item(aluminium_core::ToolbarItem::button("Share"))
            })
            .commands([Command::new("Share").shortcut(Shortcut::primary('j'))]);
        let layout = polish::mount_with(options, scenes::stack(Fault::None));
        let v = polish::command_reachability(&layout);
        assert!(
            v.len() == 1 && v[0].message.contains("no control binds it"),
            "{preset}: {v:#?}"
        );
    }
}

/// `metric_matches_platform` compares the backend's reported table with the
/// platform's: metrics that report another platform's table fail, field by
/// field.
#[test]
fn metric_matches_platform_compares_the_reported_table() {
    let options = polish::MountOptions::new(Preset::Windows, scenes::SIZE)
        .reference(polish::PlatformReference::of(Preset::MacOS));
    let layout = polish::mount_with(options, scenes::stack(Fault::None));
    let v = polish::metric_matches_platform(&layout);
    // Windows' window margin is 24, macOS's 20.
    assert!(
        v.iter()
            .any(|v| v.message.contains("window_margin = 24") && v.message.contains("20")),
        "{v:#?}"
    );
}

/// A control's key equivalent binds the command whose title it shows, not
/// any command declaring that shortcut: a toolbar Share declaring ⌘J is
/// unbound when a Delete button holds the only ⌘J, and bound by a Share
/// button holding it.
#[test]
fn a_shortcut_binds_only_its_own_command() {
    use aluminium_core::{Button, Shortcut, VStack};
    use polish::Command;
    let j = Shortcut::primary('j');
    for (holder, bound) in [("Delete", false), ("Share", true)] {
        let options = polish::MountOptions::new(Preset::MacOS, scenes::SIZE)
            .toolbar(|| {
                aluminium_core::Toolbar::new().item(aluminium_core::ToolbarItem::button("Share"))
            })
            .commands([Command::new("Share").shortcut(j)]);
        let layout = polish::mount_with(options, move || {
            VStack::new().child(Button::new(holder).shortcut(j)).into()
        });
        assert!(
            layout
                .nodes
                .iter()
                // The polish model has macOS' keyboard on every host.
                .any(|n| n.text == holder
                    && n.key_equivalent
                        == Some(Shortcut::primary_for('j', aluminium_core::Platform::MacOS))),
            "the button holds ⌘J"
        );
        let v = polish::command_reachability(&layout);
        if bound {
            assert_eq!(v, [], "{holder}");
        } else {
            assert!(
                v.len() == 1
                    && v[0].message.contains("no control binds it")
                    && v[0].message.contains("holds it"),
                "{holder}: {v:#?}"
            );
        }
    }
}

/// Without a `PlatformMetrics` getter (a native driver in heuristic mode
/// lays out with the core's defaults), the reported-table comparison is
/// not run, and that is reported as a pending criterion, not passed
/// silently: the mismatched table that fails above passes
/// `metric_matches_platform` here only with the pending line beside it.
#[test]
fn a_missing_metrics_getter_is_a_pending_criterion() {
    use aluminium_testkit::polish::Controls;
    let reported = polish::MountOptions::new(Preset::Windows, scenes::SIZE)
        .reference(polish::PlatformReference::of(Preset::MacOS));
    let layout = polish::mount_with(reported.clone(), scenes::stack(Fault::None));
    assert_eq!(
        polish::pending_criteria(&layout),
        vec![],
        "a read table is judged"
    );
    let unread = reported.controls(Controls::CoreDefault);
    let layout = polish::mount_with(unread, scenes::stack(Fault::None));
    assert!(
        !polish::metric_matches_platform(&layout)
            .iter()
            .any(|v| v.message.contains("the backend reports")),
        "the core's defaults are not the backend's table"
    );
    let pending = polish::pending_criteria(&layout);
    assert_eq!(pending.len(), 1, "{pending:#?}");
    assert_eq!(pending[0].criterion, polish::REPORTED_TABLE);
    assert!(
        pending[0].reason.contains("PlatformMetrics"),
        "{pending:#?}"
    );
    assert!(
        pending[0].to_string().starts_with("pending "),
        "{}",
        pending[0]
    );
}

/// `polish::mount_native` reads a layout back from a driver the caller
/// started, as `mount_on` does from one it launches: the same readback
/// finds the 2pt label misalignment on either path.
#[test]
fn mount_native_reads_back_a_driver_the_caller_started() {
    use aluminium_testkit::polish::{native, scenes, Controls};
    use aluminium_testkit::HeadlessDriver;
    for fault in [Fault::None, Fault::MisalignedLabel] {
        let options =
            polish::MountOptions::new(Preset::MacOS, scenes::SIZE).controls(Controls::CoreDefault);
        let content = scenes::settings(fault);
        let mut driver = HeadlessDriver::new(options.app(content.clone()));
        let started = polish::mount_native(&mut driver, options.clone(), content.clone()).unwrap();
        let launched =
            native::mount_on(options, content, |app| Ok(HeadlessDriver::new(app))).unwrap();
        let names = |layout: &polish::Layout| {
            let mut v: Vec<String> = polish::check_layout(layout)
                .iter()
                .map(|v| format!("{v}"))
                .collect();
            v.sort();
            v
        };
        assert_eq!(names(&started), names(&launched), "{fault:?}");
        let misaligned = polish::check_layout(&started)
            .iter()
            .any(|v| v.assertion == "form_columns_align");
        assert_eq!(misaligned, fault == Fault::MisalignedLabel, "{fault:?}");
    }
}

/// A split view's panes are native containers: the polish model mounts the
/// widgets inside them, in window coordinates (the second pane starts
/// after the first pane and the divider), not the split view alone.
#[test]
fn split_view_panes_are_descended_into() {
    use aluminium_core::prelude::*;
    use aluminium_core::protocol::SPLIT_DIVIDER_THICKNESS;
    let layout = polish::mount(Preset::MacOS, (800.0, 400.0), || {
        SplitView::new()
            .pane(Pane::new(Text::new("sidebar").test_id("sidebar")).size(200.0))
            .pane(Pane::new(Text::new("detail").test_id("detail")))
            .into()
    });
    let find = |text: &str| {
        layout
            .nodes
            .iter()
            .find(|n| n.text == text)
            .unwrap_or_else(|| panic!("no {text:?} node in {:#?}", layout.nodes.len()))
    };
    let split = layout
        .nodes
        .iter()
        .find(|n| n.kind == WidgetKind::SplitView)
        .expect("the split view");
    let sidebar = find("sidebar");
    let detail = find("detail");
    assert!(sidebar.visible && detail.visible);
    assert!(
        (sidebar.frame.x - split.frame.x).abs() < 0.01,
        "{:?}",
        sidebar.frame
    );
    let pane_1 = split.frame.x + 200.0 + SPLIT_DIVIDER_THICKNESS;
    assert!(
        detail.frame.x >= pane_1 - 0.01,
        "detail at {:?}, pane 1 starts at {pane_1}",
        detail.frame
    );
}

/// An untagged sibling between two tagged frames (a page's heading
/// between two sections) breaks their adjacency: the gap across it is not
/// a gap between them. Two tagged frames with nothing between them and an
/// off-scale gap still fail, untagged siblings elsewhere or not.
#[test]
fn an_untagged_heading_between_tagged_frames_is_not_a_gap() {
    use aluminium_core::{Column, Text};
    for preset in Preset::ALL {
        let across = mount(preset, (480.0, 360.0), || {
            Column::new()
                .gap(Space::Group)
                .child(Text::new("One").test_id("page.content"))
                .child(Text::new("Heading").font_size(23.0))
                .child(Text::new("Two").test_id("page.content"))
                .into()
        });
        assert_eq!(polish::spacing_on_scale(&across), [], "{preset}");
        let adjacent = mount(preset, (480.0, 360.0), || {
            Column::new()
                .child(Text::new("Heading").font_size(23.0))
                .child(
                    Column::new()
                        .gap(7.0)
                        .child(Text::new("One").test_id("page.content"))
                        .child(Text::new("Two").test_id("page.content")),
                )
                .into()
        });
        let v = polish::spacing_on_scale(&adjacent);
        assert!(
            v.iter().any(|v| v.message.contains("vertical gap of 7")),
            "{preset}: {v:#?}"
        );
    }
}

/// A tagged container's inset is measured for each row of its content,
/// not for each widget: a widget after a sibling in a row, or a row's
/// trailing button, passes when the row is inset on the scale; a centred
/// line under a wider one passes. The row inset off the scale still fails,
/// for one widget and for a row of them.
#[test]
fn a_containers_inset_is_measured_for_the_row() {
    use aluminium_core::components::content::Group;
    use aluminium_core::{Align, Button, Column, HStack, Insets, Text};
    // A group (tagged `group`), which aligns its content by its visible
    // edges.
    let group = |padding: Insets, content: View| -> View {
        Group::untitled().padding(padding).child(content).into()
    };
    let on_scale = || Insets::all(Space::Related);
    for preset in Preset::ALL {
        let clean = mount(preset, (480.0, 360.0), move || {
            Column::new()
                .align(Align::Start)
                .gap(Space::Group)
                // Buttons in a row, the row hugging the leading edge.
                .child(group(
                    on_scale(),
                    HStack::new()
                        .spacing(Space::Control)
                        .child(Button::new("First").test_id("group.item"))
                        .child(Button::new("Second").test_id("group.item"))
                        .into(),
                ))
                // A banner's message and its trailing button.
                .child(group(
                    on_scale(),
                    HStack::new()
                        .spacing(Space::Control)
                        .child(Text::new("Something changed.").test_id("banner.message"))
                        .child(Button::new("Undo").test_id("banner.action"))
                        .into(),
                ))
                // An empty state: a narrow line centred under a wide one.
                .child(group(
                    on_scale(),
                    Column::new()
                        .align(Align::Center)
                        .child(Text::new("Nothing selected at the moment").test_id("empty.title"))
                        .child(Text::new("Pick one").test_id("empty.message"))
                        .into(),
                ))
                .into()
        });
        let v: Vec<_> = polish::spacing_on_scale(&clean)
            .into_iter()
            .filter(|v| v.message.contains(" is inset "))
            .collect();
        assert_eq!(v, [], "{preset}");
        for content in [
            || -> View { Text::new("Alone").test_id("group.item").into() },
            || -> View {
                HStack::new()
                    .spacing(Space::Control)
                    .child(Button::new("First").test_id("group.item"))
                    .child(Button::new("Second").test_id("group.item"))
                    .into()
            },
        ] {
            let off = mount(preset, (480.0, 360.0), move || {
                Column::new()
                    .align(Align::Start)
                    .child(group(Insets::all(7.0), content()))
                    .into()
            });
            let v = polish::spacing_on_scale(&off);
            assert!(
                v.iter().any(|v| v.message.contains("is inset 7 / 7")),
                "{preset}: {v:#?}"
            );
        }
    }
}

/// Two real `Form`s on one page (both tagged with the empty group, as
/// every `Form` is) are separate forms: their label columns differ and
/// neither assertion compares them. A label moved off the column within
/// the second form still fails.
#[test]
fn separate_forms_on_one_page_are_not_compared() {
    use aluminium_core::components::{Field, Form, Page};
    use aluminium_core::theme::FormStyle;
    use aluminium_core::{Text, TextInput};
    let page = || -> View {
        let first = Form::new()
            .style(FormStyle::Columns)
            .field(Field::new("Name", TextInput::new))
            .field(Field::new("Email", TextInput::new));
        let second = Form::new()
            .style(FormStyle::Columns)
            .field(Field::new("Shipping address", TextInput::new))
            .field(Field::new("Delivery instructions", TextInput::new));
        Page::new()
            .child(first)
            .child(Text::new("Delivery").font_size(17.0))
            .child(second)
            .into()
    };
    for preset in Preset::ALL {
        let mut layout = mount(preset, (560.0, 400.0), page);
        let forms = polish::forms(&layout);
        assert_eq!(forms.len(), 2, "{preset}: {forms:#?}");
        assert_eq!(polish::form_columns_align(&layout), [], "{preset}");
        assert_eq!(polish::baselines_align(&layout), [], "{preset}");
        let label = layout
            .nodes
            .iter_mut()
            .find(|n| n.visible && n.text == "Shipping address")
            .expect("the label");
        label.frame.x -= 2.0;
        let v = polish::form_columns_align(&layout);
        assert!(
            v.iter()
                .any(|v| v.message.contains("\"Shipping address\"") && v.message.contains("#2")),
            "{preset}: {v:#?}"
        );
    }
}

/// Grouped rows apart as cards (Windows' settings cards, #46) align like
/// joined rows: each label at its card's leading inset, each control at
/// its trailing inset, whatever the controls' widths, and a control moved
/// off that inset fails. The cards, not the hidden group surface, are the
/// rows.
#[test]
fn grouped_rows_as_cards_align_on_each_card() {
    use aluminium_core::components::{Field, Form, Page};
    use aluminium_core::theme::FormStyle;
    use aluminium_core::{Slider, Switch};
    let page = || -> View {
        Page::new()
            .child(
                Form::new()
                    .style(FormStyle::Grouped)
                    .field(Field::new("Volume", || Slider::new(0.0, 1.0)))
                    .field(Field::new("Muted", Switch::new)),
            )
            .into()
    };
    // Where the cards are hidden (one joined group: macOS, GNOME), the
    // group's rows are compared instead, and a moved control still fails.
    for preset in [Preset::MacOS, Preset::Gnome] {
        let mut layout = mount(preset, (560.0, 400.0), page);
        assert_eq!(polish::form_columns_align(&layout), [], "{preset}");
        let switch = layout
            .nodes
            .iter_mut()
            .find(|n| n.kind == aluminium_core::WidgetKind::Switch)
            .expect("the switch");
        switch.frame.x -= 6.0;
        let v = polish::form_columns_align(&layout);
        assert!(
            v.iter().any(|v| v.message.contains("trailing edge")),
            "{preset}: {v:#?}"
        );
    }
    let mut layout = mount(Preset::Windows, (560.0, 400.0), page);
    let cards = layout
        .nodes
        .iter()
        .filter(|n| n.visible && n.tags.iter().any(|t| t.name == "form.card"))
        .count();
    assert_eq!(cards, 2, "Windows shows each grouped row as a card");
    assert_eq!(polish::form_columns_align(&layout), []);
    let switch = layout
        .nodes
        .iter_mut()
        .find(|n| n.kind == aluminium_core::WidgetKind::Switch)
        .expect("the switch");
    switch.frame.x -= 6.0;
    let v = polish::form_columns_align(&layout);
    assert!(
        v.iter().any(|v| v.message.contains("trailing edge")),
        "{v:#?}"
    );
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

/// A loopback driver that leaves one widget out of the native tree, as a
/// backend that dropped it.
struct Dropping {
    inner: aluminium_testkit::HeadlessDriver,
    dropped: Option<aluminium_core::WidgetId>,
    /// The metrics table its core lays out with, as it reports it.
    installed: Option<(aluminium_core::Platform, aluminium_core::LayoutMetrics)>,
}

impl aluminium_core::inspect::BackendTestDriver for Dropping {
    fn pump(&mut self, max: std::time::Duration) {
        self.inner.pump(max);
    }
    fn snapshot(
        &self,
        id: aluminium_core::WidgetId,
    ) -> Option<aluminium_core::inspect::WidgetSnapshot> {
        self.inner.snapshot(id)
    }
    fn perform(
        &mut self,
        id: aluminium_core::WidgetId,
        action: aluminium_core::inspect::NativeAction,
    ) {
        self.inner.perform(id, action);
    }
}

/// The core's defaults with another platform and layout table.
struct Table(aluminium_core::Platform, aluminium_core::LayoutMetrics);

impl aluminium_core::PlatformMetrics for Table {
    fn control_metrics(
        &self,
        kind: aluminium_core::WidgetKind,
        size: aluminium_core::ControlSize,
    ) -> aluminium_core::ControlMetrics {
        aluminium_core::DefaultMetrics.control_metrics(kind, size)
    }
    fn body_font(&self) -> aluminium_core::TextStyle {
        aluminium_core::DefaultMetrics.body_font()
    }
    fn system_color(
        &self,
        color: aluminium_core::SystemColor,
        appearance: aluminium_core::Appearance,
    ) -> aluminium_core::Rgba {
        aluminium_core::DefaultMetrics.system_color(color, appearance)
    }
    fn platform(&self) -> aluminium_core::Platform {
        self.0
    }
    fn layout_metrics(&self) -> aluminium_core::LayoutMetrics {
        self.1
    }
}

impl aluminium_testkit::TestDriverExt for Dropping {
    fn perform_window(
        &mut self,
        window: aluminium_core::WindowId,
        action: &aluminium_testkit::WindowAction,
    ) {
        self.inner.perform_window(window, action);
    }
    fn window(&self, window: aluminium_core::WindowId) -> aluminium_testkit::WindowReadback {
        self.inner.window(window)
    }
    fn advance(&mut self, ms: u64) {
        self.inner.advance(ms);
    }
    fn input(&mut self, input: &aluminium_testkit::Input) -> Result<(), String> {
        self.inner.input(input)
    }
    fn capabilities(&self) -> Option<aluminium_core::Capabilities> {
        self.inner.capabilities()
    }
    fn installed_metrics(&self) -> Option<std::rc::Rc<dyn aluminium_core::PlatformMetrics>> {
        let (platform, layout) = self.installed?;
        Some(std::rc::Rc::new(Table(platform, layout)))
    }
    fn native_tree(
        &self,
        windows: &[aluminium_core::WindowId],
    ) -> Option<
        Vec<(
            aluminium_core::WidgetId,
            Option<aluminium_core::NativeParent>,
        )>,
    > {
        let mut tree = self.inner.native_tree(windows)?;
        tree.retain(|(id, _)| Some(*id) != self.dropped);
        Some(tree)
    }
}

/// Native polish mounts its shadow with the driver's capabilities: a
/// backend without native split views composes the split view from
/// widgets, and the shadow composes it the same way, with the same ids.
#[test]
fn native_polish_shadows_the_drivers_capabilities() {
    use aluminium_core::headless::headless_capabilities;
    use aluminium_core::prelude::*;
    use aluminium_testkit::polish::Controls;
    let content = || -> View {
        SplitView::new()
            .pane(Pane::new(Text::new("sidebar")).size(200.0))
            .pane(Pane::new(Text::new("detail")))
            .into()
    };
    let options =
        polish::MountOptions::new(Preset::MacOS, (800.0, 400.0)).controls(Controls::CoreDefault);
    let mut capabilities = headless_capabilities();
    capabilities.split_views = false;
    let mut driver =
        aluminium_testkit::HeadlessDriver::with_capabilities(options.app(content), capabilities);
    let layout = polish::mount_native(&mut driver, options, content).expect("mounts");
    assert!(
        !layout.nodes.iter().any(|n| n.kind == WidgetKind::SplitView),
        "composed from widgets, as the driver does"
    );
    for text in ["sidebar", "detail"] {
        assert!(
            layout.nodes.iter().any(|n| n.visible && n.text == text),
            "{text}"
        );
    }
}

/// Native polish compares the backend with the shadow's tree at each
/// resize: a label the app shows only below 420pt is gone after the
/// harness widens the 400pt window, natively and in the shadow alike, and
/// that is no backend defect. A widget the backend drops at every size
/// still fails.
#[test]
fn native_polish_expects_the_tree_at_each_size() {
    use aluminium_core::prelude::*;
    use aluminium_core::use_window_size;
    use aluminium_testkit::polish::Controls;
    let content = || -> View {
        let size = use_window_size();
        Column::new()
            .child(Text::new("always"))
            .child(Dyn::new(move || {
                if size.get().width < 420.0 {
                    Text::new("narrow only").into()
                } else {
                    Column::new().into()
                }
            }))
            .into()
    };
    let options =
        polish::MountOptions::new(Preset::MacOS, (400.0, 300.0)).controls(Controls::CoreDefault);
    let mut driver = aluminium_testkit::HeadlessDriver::new(options.app(content));
    let layout = polish::mount_native(&mut driver, options.clone(), content).expect("mounts");
    assert!(layout.nodes.iter().any(|n| n.text == "narrow only"));

    let inner = aluminium_testkit::HeadlessDriver::new(options.app(content));
    let probe = polish::mount_with(options.clone(), content);
    let always = probe
        .nodes
        .iter()
        .find(|n| n.text == "always")
        .expect("the label")
        .id;
    let mut dropping = Dropping {
        inner,
        dropped: Some(always),
        installed: None,
    };
    let error = polish::mount_native(&mut dropping, options, content).expect_err("dropped");
    assert!(error.contains("is not in the native tree"), "{error}");
}

/// Forms side by side (the gallery's Forms page: specimens in a row) are
/// separate forms: their sections share rows but not columns, so neither
/// assertion compares the two label columns, which differ. A label moved
/// off its column in the second still fails. (Two Columns forms: a stacked
/// specimen has its own core finding, a label's alignment inset off the
/// control's edge, which example_polish lists for WS-10.)
#[test]
fn side_by_side_forms_are_not_compared() {
    use aluminium_core::components::{Field, Form, Page};
    use aluminium_core::theme::FormStyle;
    use aluminium_core::{Column, HStack, TextInput};
    let page = || -> View {
        let columns = Form::new()
            .style(FormStyle::Columns)
            .field(Field::new("Name", TextInput::new))
            .field(Field::new("Email", TextInput::new));
        let wide = Form::new()
            .style(FormStyle::Columns)
            .field(Field::new("Shipping address", TextInput::new))
            .field(Field::new("Delivery instructions", TextInput::new));
        Page::new()
            .child(
                HStack::new()
                    .spacing(Space::Group)
                    .child(Column::new().grow().child(columns))
                    .child(Column::new().grow().child(wide)),
            )
            .into()
    };
    for preset in Preset::ALL {
        let mut layout = mount(preset, (900.0, 400.0), page);
        let forms = polish::forms(&layout);
        assert_eq!(forms.len(), 2, "{preset}: {forms:#?}");
        assert_eq!(polish::form_columns_align(&layout), [], "{preset}");
        assert_eq!(polish::baselines_align(&layout), [], "{preset}");
        let label = layout
            .nodes
            .iter_mut()
            .find(|n| n.visible && n.text == "Delivery instructions")
            .expect("the label");
        label.frame.x -= 2.0;
        let v = polish::form_columns_align(&layout);
        assert!(
            v.iter()
                .any(|v| v.message.contains("\"Delivery instructions\"")),
            "{preset}: {v:#?}"
        );
    }
}

/// A widget the app adds only above a width (420 pt here) is required
/// natively at the resize sizes that reach it, not only those in the
/// initial layout: a backend that never shows it fails native polish.
#[test]
fn a_widget_shown_only_when_wider_is_required_natively() {
    use aluminium_core::prelude::*;
    use aluminium_core::use_window_size;
    use aluminium_testkit::polish::Controls;
    let content = || -> View {
        let size = use_window_size();
        Column::new()
            .child(Text::new("always"))
            .child(Dyn::new(move || {
                if size.get().width > 420.0 {
                    Text::new("wide only").into()
                } else {
                    Column::new().into()
                }
            }))
            .into()
    };
    let options =
        polish::MountOptions::new(Preset::MacOS, (400.0, 300.0)).controls(Controls::CoreDefault);
    let shadow = polish::mount_with(options.clone(), content);
    let wide = *shadow
        .resized
        .iter()
        .flat_map(|frames| frames.keys())
        .find(|id| shadow.by_id(**id).is_none())
        .expect("the shadow adds a widget at a wider size");
    // A backend that shows it passes.
    let mut showing = aluminium_testkit::HeadlessDriver::new(options.app(content));
    polish::mount_native(&mut showing, options.clone(), content).expect("shown at that size");
    // One that leaves it out does not.
    let mut dropping = Dropping {
        inner: aluminium_testkit::HeadlessDriver::new(options.app(content)),
        dropped: Some(wide),
        installed: None,
    };
    let error = polish::mount_native(&mut dropping, options, content)
        .expect_err("the backend never shows the wide-only label");
    assert!(error.contains(&wide.to_string()), "{error}");
}

/// `metric_matches_platform` compares the table the driver's core lays out
/// with (`UiCore::metrics`, the backend's production table) with the
/// platform reference: a wrong window margin (20 changed to 120) is
/// reported. A core on the default table (another platform's) or a driver
/// that does not report its table leaves the comparison pending.
#[test]
fn the_backends_installed_metrics_table_is_compared() {
    use aluminium_core::Platform;
    use aluminium_testkit::polish::{scenes, Controls};
    let run = |preset: Preset, installed| {
        let options =
            polish::MountOptions::new(preset, scenes::SIZE).controls(Controls::CoreDefault);
        let content = scenes::stack(Fault::None);
        let mut driver = Dropping {
            inner: aluminium_testkit::HeadlessDriver::new(options.app(content.clone())),
            dropped: None,
            installed,
        };
        polish::native::mount_native(&mut driver, options, content).expect("mounts")
    };
    let right = polish::PlatformReference::of(Preset::MacOS).layout;
    let layout = run(Preset::MacOS, Some((Platform::MacOS, right)));
    assert_eq!(
        polish::pending_criteria(&layout),
        vec![],
        "a read table is judged"
    );
    let reports = |layout: &polish::Layout| -> Vec<String> {
        polish::metric_matches_platform(layout)
            .into_iter()
            .map(|v| v.message)
            .filter(|m| m.contains("the backend reports"))
            .collect()
    };
    assert_eq!(reports(&layout), Vec::<String>::new());
    let mut wrong = right;
    wrong.window_margin = 120.0;
    let layout = run(Preset::MacOS, Some((Platform::MacOS, wrong)));
    let found = reports(&layout);
    assert!(
        found.iter().any(|m| m.contains("window_margin = 120")),
        "{found:#?}"
    );
    // The core's default table reports macOS: it says nothing about GNOME.
    let layout = run(Preset::Gnome, Some((Platform::MacOS, right)));
    assert_eq!(reports(&layout), Vec::<String>::new());
    let pending = polish::pending_criteria(&layout);
    assert_eq!(pending.len(), 1, "{pending:#?}");
    assert!(pending[0].reason.contains("MacOS"), "{pending:#?}");
    let layout = run(Preset::MacOS, None);
    assert_eq!(polish::pending_criteria(&layout).len(), 1);
}

/// WS-11C3 gap 3a: a view laid out with the app's commands. A
/// `Button::command` takes its command's title (and so its width and its
/// clipping at 200%) only when the app declares the command.
#[test]
fn the_app_builder_gives_command_buttons_their_titles() {
    use aluminium_core::components::shell::{Command, CommandButton, CommandGroup, Commands};
    use aluminium_core::prelude::*;
    let content = || {
        Column::new()
            .padding(20.0)
            .child(Button::command("doc.export"))
            .into()
    };
    let bare = polish::mount_with(
        polish::MountOptions::new(Preset::MacOS, (480.0, 320.0)),
        content,
    );
    let button = |layout: &polish::Layout| {
        layout
            .nodes
            .iter()
            .find(|n| n.kind == WidgetKind::Button)
            .map(|n| n.text.clone())
            .expect("a button")
    };
    assert_ne!(button(&bare), "Export as PDF…");
    let options = polish::MountOptions::new(Preset::MacOS, (480.0, 320.0)).app_with(|app| {
        app.commands(|| {
            Commands::new().command(
                CommandGroup::File,
                Command::new("doc.export", "Export as PDF…"),
            )
        })
    });
    let with_commands = polish::mount_with(options, content);
    assert_eq!(button(&with_commands), "Export as PDF…");
}

/// WS-11C3 gap 3b: a page in a split view's pane. The checks find the
/// same faults as on the same page alone in a window as wide as the pane,
/// and the window margin is measured from the pane's edges (the split view
/// filling the window is no page).
#[test]
fn a_page_in_a_split_pane_is_checked_as_the_page_alone() {
    use aluminium_core::components::shell::NavigationSplit;
    use aluminium_core::prelude::*;
    use aluminium_core::NativeParent;
    let kinds = |v: &[Violation]| {
        let mut k: Vec<String> = v.iter().map(|v| v.assertion.to_string()).collect();
        k.sort();
        k
    };
    for preset in Preset::ALL {
        for fault in [
            Fault::None,
            Fault::LiteralMargin,
            Fault::MisalignedLabel,
            Fault::OffScaleGap(5),
            Fault::NarrowLabel,
        ] {
            let page = scenes::settings(fault);
            let split = mount(preset, (760.0, 420.0), move || {
                let page = page.clone();
                NavigationSplit::new(|| Column::new().child(Text::new("Sidebar")), page).into()
            });
            // The page's scroll view fills the content pane.
            let pane = split
                .nodes
                .iter()
                .find(|n| matches!(n.parent, NativeParent::SplitPane { pane: 1, .. }))
                .expect("the content pane")
                .frame;
            let alone = polish::check_layout(&mount(
                preset,
                (pane.width, pane.height),
                scenes::settings(fault),
            ));
            let found = polish::check_layout(&split);
            assert_eq!(
                kinds(&found),
                kinds(&alone),
                "{preset} {fault:?}: {found:#?} alone {alone:#?}"
            );
            if fault == Fault::LiteralMargin {
                assert!(
                    found
                        .iter()
                        .any(|v| v.message.contains("pane 1: the content's leading inset")),
                    "{preset}: {found:#?}"
                );
            }
        }
    }
}

/// A grouped row's control slot ends where what follows the control on
/// its line ends: two rows whose controls are followed by units of
/// different widths ("pt", "minutes") out to the row's trailing inset are
/// aligned (measured by the controls alone, their insets differ).
#[test]
fn a_grouped_rows_trailing_value_ends_its_control_slot() {
    use aluminium_core::components::content::{Field, Form, Section};
    use aluminium_core::prelude::*;
    fn with_unit(control: impl Into<View>, unit: &str) -> View {
        HStack::new()
            .align(Align::Center)
            .child(control)
            .child(Text::new(unit.to_string()).color(ColorToken::SecondaryLabel))
            .into()
    }
    for preset in Preset::ALL {
        let layout = mount(preset, (560.0, 240.0), || {
            let size = signal(12.0);
            let count = signal(5.0);
            Page::new()
                .child(
                    Form::new().section(
                        Section::new("Display")
                            .field(Field::new("Text size", move || {
                                with_unit(Slider::new(9.0, 24.0).bind(size).width(180.0), "pt")
                            }))
                            .field(Field::new("Lines", move || {
                                with_unit(
                                    NumberInput::new(1.0, 120.0).bind(count).width(80.0),
                                    "minutes",
                                )
                            })),
                    ),
                )
                .into()
        });
        let grouped = !layout.tagged("form.card", "").is_empty()
            || !layout.tagged("form.row", "").is_empty()
            || layout
                .tagged("form.group", "")
                .iter()
                .any(|g| g.background.is_some_and(|bg| layout.rgba(bg).a > 0));
        assert!(grouped, "{preset}: the form is grouped");
        assert_eq!(polish::form_columns_align(&layout), [], "{preset}");
    }
}

/// A target with a larger one right behind it, the two alone in a surface,
/// is as large as that: a swatch and the gap around its ring. One that only
/// lies beside another is as large as it looks.
#[test]
fn a_target_is_as_large_as_the_one_right_behind_it() {
    use aluminium_core::controls::{ColorPicker, ColorPickerStyle};
    use aluminium_core::prelude::*;
    let found = |preset, view: fn() -> View| {
        polish::hit_targets(&mount(preset, (500.0, 300.0), view)).len()
    };
    for preset in [Preset::Windows, Preset::Gnome] {
        let swatches = || {
            ColorPicker::new(signal(Rgba::rgb(255, 0, 0)))
                .style(ColorPickerStyle::Swatches)
                .into()
        };
        assert_eq!(found(preset, swatches), 0, "{preset}");
        let beside = || {
            Surface::new()
                .child(
                    Row::new()
                        .child(Surface::new().width(30.0).height(30.0).on_click(|| {}))
                        .child(Surface::new().width(60.0).height(40.0).on_click(|| {})),
                )
                .into()
        };
        assert_eq!(found(preset, beside), 1, "{preset}");
        // What lies behind does something else: a press beside the small
        // one is not its press.
        let over = || {
            let delete = Surface::new()
                .a11y_label("Delete")
                .width(12.0)
                .height(12.0)
                .margin(Edges {
                    top: -36.0,
                    left: 24.0,
                    ..Edges::default()
                })
                .on_click(|| {});
            let open = Surface::new()
                .a11y_label("Open")
                .width(60.0)
                .height(60.0)
                .on_click(|| {});
            Surface::new()
                .child(Column::new().align(Align::Start).child(open).child(delete))
                .into()
        };
        assert_eq!(found(preset, over), 1, "{preset}: Delete over Open");
    }
}

/// A segment is as high as its track. A `Small` control is held to the
/// height it has, which is never below the small control height, 24, and not
/// let off: one a point lower is refused, and so is a regular one.
#[test]
fn segments_are_held_to_their_controls_size() {
    use aluminium_core::controls::Segmented;
    use aluminium_core::prelude::*;
    // The control's height, its own or a point lower than the theme makes
    // it, and how many targets are refused.
    let found = |preset: Preset, size, lower: f32| {
        let layout = mount(preset, (500.0, 300.0), move || {
            let segments = move || {
                Segmented::new(["Day", "Week", "Month"])
                    .control_size(size)
                    .width(300.0)
            };
            ThemeScope::modify_with(
                move |t| {
                    t.metrics.control_height_small -= lower;
                    t.metrics.control_height_regular -= lower;
                    // The text sets the height of a small one.
                    let padding = t.components.segment.rest.padding;
                    let mut padding = padding.map(|p| p.resolve(t)).unwrap_or_default();
                    padding.top -= lower;
                    t.components.segment.rest.padding = Some(Insets {
                        top: padding.top.into(),
                        left: padding.left.into(),
                        bottom: padding.bottom.into(),
                        right: padding.right.into(),
                    });
                },
                move || Column::new().align(Align::Start).child(segments()),
            )
            .into()
        });
        let high = layout.nodes[0].frame.height;
        (high, polish::hit_targets(&layout).len())
    };
    for (preset, least) in [(Preset::Windows, 32.0), (Preset::Gnome, 34.0)] {
        for size in [ControlSize::Small, ControlSize::Regular] {
            let (high, refused) = found(preset, size, 0.0);
            assert_eq!(refused, 0, "{preset} {size:?} {high}");
            match size {
                ControlSize::Small => assert!((24.0..least).contains(&high), "{high}"),
                _ => assert_eq!(high, least),
            }
            // The three and the track.
            let lower = found(preset, size, 1.0);
            assert_eq!(lower, (high - 1.0, 4), "{preset} {size:?}");
        }
    }
}

/// `hit_targets` (phase 5c ruling): a push button is held to the
/// platform's minimum (34 on GNOME, 20 on macOS); a check box, radio
/// group or switch to WCAG 2.5.8's 24 pt, or its spacing exception. A
/// 19 pt check row with room around it passes on macOS; two packed
/// together fail; GTK's 26 pt check row and 46 x 26 switch pass on GNOME,
/// where a 26 pt button does not.
#[test]
fn indicator_controls_are_held_to_wcag_and_buttons_to_the_platform() {
    use aluminium_core::prelude::*;
    let found = |preset, gap: f32, button: Option<f32>| {
        let layout = mount(preset, (400.0, 300.0), move || {
            let mut column = Column::new()
                .padding(20.0)
                .gap(gap)
                .child(Checkbox::new("First"))
                .child(Checkbox::new("Second"))
                .child(Switch::new());
            if let Some(height) = button {
                column = column.child(Button::new("Go").height(height));
            }
            column.into()
        });
        polish::hit_targets(&layout)
            .into_iter()
            .map(|v| v.message)
            .collect::<Vec<_>>()
    };
    assert_eq!(found(Preset::MacOS, 8.0, None), Vec::<String>::new());
    let packed = found(Preset::MacOS, 0.0, None);
    assert!(
        packed
            .iter()
            .any(|m| m.contains("\"First\"") && m.contains("WCAG 2.5.8")),
        "{packed:?}"
    );
    assert_eq!(found(Preset::Gnome, 0.0, None), Vec::<String>::new());
    let gnome = found(Preset::Gnome, 6.0, Some(26.0));
    assert_eq!(gnome.len(), 1, "{gnome:?}");
    assert!(
        gnome[0].contains("below the minimum hit target 34"),
        "{gnome:?}"
    );
    // GTK's sizes, in the preset.
    use aluminium_core::metrics::PlatformMetrics;
    let check = PresetMetrics::new(Preset::Gnome)
        .control_metrics(WidgetKind::Checkbox, ControlSize::Regular);
    let line = (13.0f32 * 1.4).ceil();
    assert_eq!(line + check.chrome.height, 26.0);
    let switch =
        PresetMetrics::new(Preset::Gnome).control_metrics(WidgetKind::Switch, ControlSize::Regular);
    assert_eq!(
        (switch.default_width, switch.default_height),
        (Some(46.0), Some(26.0))
    );
}
