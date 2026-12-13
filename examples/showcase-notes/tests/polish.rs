//! The Notes showcase passes the `polish` assertions (`DESIGN_SYSTEM.md`
//! §9.1) headless under each platform preset, at its default and minimum
//! sizes, in light and dark (WAVE4B §3.3 acceptance).
//!
//! The polish model mounts the window's content without the app's shell
//! (no toolbar, menus or settings), so what it checks is the content: the
//! sidebar, the note list, the editor and the status bar.
//!
//! Violations another workstream owns are listed in [`KNOWN`] with the
//! owner; each entry must still match, so it is deleted when the fix
//! lands.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod notes;

use aluminium::Appearance;
use aluminium_testkit::polish::{
    check_layout, check_scene, mount_with, MountOptions, Preset, Violation,
};

struct Known {
    assertion: &'static str,
    contains: &'static str,
    why: &'static str,
}

/// Known failures, by owner.
///
/// * `contrast` in the status bar under the Fluent preset in dark (WS-7):
///   the polish model resolves the status bar's system background colour
///   to its light-mode value (`#F3F3F3`) under the Fluent preset in dark,
///   behind the dark-mode secondary label, as WS-11B's `KNOWN` list also
///   records for the small examples. The app colours text only with tokens.
const KNOWN: &[Known] = &[
    Known {
        assertion: "contrast",
        contains: "\"5 notes\"",
        why: "WS-7: dark Fluent system colours in the polish model",
    },
    Known {
        assertion: "contrast",
        contains: "\"Edited 12 December 2026\"",
        why: "WS-7: dark Fluent system colours in the polish model",
    },
];

#[test]
fn notes_passes_polish_under_every_preset() {
    let mut failures = Vec::new();
    let mut matched = vec![false; KNOWN.len()];
    let mut check = |what: String, v: Violation| match KNOWN
        .iter()
        .position(|k| k.assertion == v.assertion && v.message.contains(k.contains))
    {
        Some(i) => matched[i] = true,
        None => failures.push(format!("{what}: {v}")),
    };
    let sizes = [
        ("default", notes::DEFAULT_SIZE),
        ("minimum", notes::MIN_SIZE),
    ];
    for preset in Preset::ALL {
        for (which, size) in sizes {
            let content = || (notes::app().windows[0].builder)();
            for v in check_scene(preset, size, content) {
                check(format!("{preset} {which}"), v);
            }
            let dark = mount_with(
                MountOptions::new(preset, size).appearance(Appearance::Dark),
                content,
            );
            for v in check_layout(&dark) {
                check(format!("{preset} {which} dark"), v);
            }
        }
    }
    for (k, m) in KNOWN.iter().zip(matched) {
        if !m {
            failures.push(format!(
                "known {} ({:?}, {}) no longer happens: delete it",
                k.assertion, k.contains, k.why
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "{} violations:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
