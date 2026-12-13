//! The seven small examples pass the `polish` assertions
//! (`DESIGN_SYSTEM.md` §9.1) headless under each platform's design system
//! (WS-11 Phase B acceptance): spacing on the scale, the page's window
//! margin, aligned form columns and leading edges, no clipped text (also
//! at 200% text), hit targets, the pixel grid at four scales, button order
//! and contrast. Each example's window is mounted at its default and its
//! minimum size, in light and dark.
//!
//! Failures that belong to another workstream are listed in [`KNOWN`],
//! each with its owner; every entry must still match a violation, so it
//! is deleted when the fix lands (as with the conformance expected-fail
//! lists).
//!
//! Also checks that every capture scene the examples supply for the visual
//! snapshots runs headless.

use aluminium_core::theme::Platform;
use aluminium_core::Appearance;
use aluminium_testkit::examples::{capture_scenes, Example};
use aluminium_testkit::polish::{check_layout, check_scene, mount_with, MountOptions, Preset};
use aluminium_testkit::{run, HeadlessTarget};

/// The rebuilt examples (the `no_literals` list).
const EXAMPLES: [&str; 7] = [
    "calc-rs",
    "colors-rs",
    "counter-rs",
    "crud-rs",
    "temperature-rs",
    "tictactoe-rs",
    "todo-rs",
];

/// A violation another workstream owns: in `example`, of `assertion`,
/// whose message contains `contains`.
struct Known {
    example: &'static str,
    assertion: &'static str,
    contains: &'static str,
}

/// Known failures, by owner.
///
/// * `contrast` (WS-7): the layout-level check has no native-exception
///   waiver (backlog: "use `Theme::contrast_issues` for the contrast
///   assertion"), so the platforms' own secondary label (3.8–3.9:1) and
///   white on the system accent (4.0:1) fail it; and the polish model
///   resolves system colours in dark under the GNOME and Fluent presets to
///   light-mode values (black secondary text on a dark window; a #BDBDBD
///   control fill under white text). The examples colour text only with
///   tokens (the `no_literals` lint), and the presets' token pairs are
///   checked with the waiver in
///   [`the_presets_pass_contrast_with_their_native_exceptions`].
/// * `pixel_grid` on `0x0` frames (WS-7 / WS-10): a form keeps the cells
///   of the presenters it is not using as hidden 0×0 labels, which the
///   assertion still requires to sit on the device-pixel grid.
/// * `hit_targets` on the segmented control's segments (WS-2 / WS-7): each
///   segment is a clickable surface 23pt tall inside the 32pt (Fluent) or
///   34pt (GNOME) control, which is the hit target.
/// * `no_clipped_text` in crud's list at 200% text (WS-10): a `ListRow`
///   title neither wraps nor truncates, so a long name runs past the
///   sidebar.
const KNOWN: &[Known] = &[
    Known {
        example: "calc-rs",
        assertion: "contrast",
        contains: "",
    },
    Known {
        example: "colors-rs",
        assertion: "contrast",
        contains: "",
    },
    Known {
        example: "crud-rs",
        assertion: "contrast",
        contains: "",
    },
    Known {
        example: "tictactoe-rs",
        assertion: "contrast",
        contains: "",
    },
    Known {
        example: "todo-rs",
        assertion: "contrast",
        contains: "",
    },
    Known {
        example: "colors-rs",
        assertion: "pixel_grid",
        contains: " 0x0]]",
    },
    Known {
        example: "crud-rs",
        assertion: "pixel_grid",
        contains: " 0x0]]",
    },
    Known {
        example: "temperature-rs",
        assertion: "pixel_grid",
        contains: " 0x0]]",
    },
    Known {
        example: "colors-rs",
        assertion: "hit_targets",
        contains: "x23]] in window 1 is",
    },
    Known {
        example: "crud-rs",
        assertion: "no_clipped_text",
        contains: "Mustermann",
    },
];

fn known(example: &str, v: &aluminium_testkit::polish::Violation) -> Option<usize> {
    KNOWN.iter().position(|k| {
        k.example == example && k.assertion == v.assertion && v.message.contains(k.contains)
    })
}

#[test]
fn the_rebuilt_examples_pass_polish_under_every_preset() {
    let mut failures = Vec::new();
    let mut matched = vec![false; KNOWN.len()];
    let mut check =
        |name: &str, what: String, v: aluminium_testkit::polish::Violation| match known(name, &v) {
            Some(i) => matched[i] = true,
            None => failures.push(format!("{what}: {v}")),
        };
    for name in EXAMPLES {
        let window = &Example::named(name).app().windows[0];
        let sizes = [
            ("default", (window.width, window.height)),
            ("minimum", (window.min_width, window.min_height)),
        ];
        for preset in Preset::ALL {
            for (which, size) in sizes {
                // A fresh app (and fresh state) for each mount.
                let content = move || (Example::named(name).app().windows[0].builder)();
                for v in check_scene(preset, size, content) {
                    check(name, format!("{name} {preset} {which} {size:?}"), v);
                }
                let dark = mount_with(
                    MountOptions::new(preset, size).appearance(Appearance::Dark),
                    content,
                );
                for v in check_layout(&dark) {
                    check(name, format!("{name} {preset} {which} {size:?} dark"), v);
                }
            }
        }
    }
    for (k, matched) in KNOWN.iter().zip(matched) {
        if !matched {
            failures.push(format!(
                "known {} failure in {} ({:?}) no longer happens: delete its entry",
                k.assertion, k.example, k.contains
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} polish violations:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

/// The token pairs the examples' text uses pass contrast under each
/// preset, with the native exceptions the coordinator allows (a platform's
/// own preset, its composited colours unchanged).
#[test]
fn the_presets_pass_contrast_with_their_native_exceptions() {
    for (preset, platform) in [
        (Preset::MacOS, Platform::MacOS),
        (Preset::Windows, Platform::Windows),
        (Preset::Gnome, Platform::Linux),
    ] {
        let issues = preset.theme().contrast_issues(platform);
        assert!(issues.is_empty(), "{preset}: {issues:?}");
    }
}

#[test]
fn every_capture_scene_runs_headless() {
    let scenes = capture_scenes();
    assert!(!scenes.is_empty());
    for scene in scenes {
        let scenario = (scene.scenario)();
        assert_eq!(scenario.name, scene.name, "a scene's scenario has its name");
        run(&scenario, &mut HeadlessTarget::new(scenario.app()))
            .unwrap_or_else(|e| panic!("{}: {e}", scene.name));
    }
}

#[test]
fn every_rebuilt_example_has_capture_scenes() {
    let scenes = capture_scenes();
    for name in EXAMPLES {
        let short = name.trim_end_matches("-rs");
        assert!(
            scenes
                .iter()
                .any(|s| s.name == short || s.name.starts_with(&format!("{short}-"))),
            "{name} has no capture scene"
        );
    }
}
