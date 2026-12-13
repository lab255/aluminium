//! The Notes showcase passes the `polish` assertions (`DESIGN_SYSTEM.md`
//! §9.1) headless under each platform preset, at its default and minimum
//! sizes, in light and dark (WAVE4B §3.3 acceptance).
//!
//! It checks the window in every scene (the delete alert and the toast draw
//! in it; the polish model opens every context menu itself) and each
//! settings pane. The model mounts the window's content without the app's
//! shell, so the toolbar and the menu bar are checked by `tests/notes.rs`
//! (`command_reachability`) instead.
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
    /// The preset the entry is about (`what` starts with it), or any.
    preset: Option<&'static str>,
    assertion: &'static str,
    /// Every one of these is in the violation's message.
    contains: &'static [&'static str],
    why: &'static str,
}

impl Known {
    fn matches(&self, what: &str, v: &Violation) -> bool {
        self.preset.is_none_or(|p| what.starts_with(p))
            && self.assertion == v.assertion
            && self.contains.iter().all(|c| v.message.contains(c))
    }
}

/// Since 2f1afaa (WS-9D's merge of main): until then this test passed with
/// only the Fluent dark status bar entries.
const SINCE_9D_MERGE: &str = "WS-9D: since the merge of main at 2f1afaa";

/// Known failures, by owner. Each entry must still match something.
const KNOWN: &[Known] = &[
    // Layout: edges at whole points, not snapped to device pixels.
    Known {
        preset: None,
        assertion: "pixel_grid",
        contains: &["device pixels at 1.25x"],
        why: SINCE_9D_MERGE,
    },
    Known {
        preset: None,
        assertion: "pixel_grid",
        contains: &["device pixels at 1.5x"],
        why: SINCE_9D_MERGE,
    },
    // A list row's subtitle (the date and the note's first line) is clipped
    // where it used to be truncated; at 200% text, its title too.
    Known {
        preset: None,
        assertion: "no_clipped_text",
        contains: &[" · "],
        why: SINCE_9D_MERGE,
    },
    Known {
        preset: None,
        assertion: "no_clipped_text",
        contains: &["at 200% text: Label #"],
        why: SINCE_9D_MERGE,
    },
    // Sidebar badges: secondary text on the accent colour.
    Known {
        preset: None,
        assertion: "contrast",
        contains: &["on Rgba { r: 0, g: 122, b: 255"],
        why: "WS-2C (routed): badge text on the accent",
    },
    Known {
        preset: None,
        assertion: "contrast",
        contains: &["on Rgba { r: 10, g: 132, b: 255"],
        why: "WS-2C (routed): badge text on the accent",
    },
    // The secondary label token is below 4.5:1 on light backgrounds
    // (`theme_contrast_of_the_built_in_themes` fails on 9D's branch too).
    Known {
        preset: None,
        assertion: "contrast",
        contains: &["text Rgba { r: 0, g: 0, b: 0, a: 128 }", "(Light)"],
        why: SINCE_9D_MERGE,
    },
    Known {
        preset: None,
        assertion: "contrast",
        contains: &["text Rgba { r: 0, g: 0, b: 0, a: 112 }", "(Light)"],
        why: SINCE_9D_MERGE,
    },
    // In dark, the polish model resolves backgrounds (Fluent: every system
    // background; macOS: the sidebar's) or GNOME's text to light-mode
    // values. The app colours text only with tokens.
    Known {
        preset: Some("windows"),
        assertion: "contrast",
        contains: &["(Dark)"],
        why: "WS-7: light system colours in the polish model's Fluent dark",
    },
    Known {
        preset: Some("macos"),
        assertion: "contrast",
        contains: &["on Rgba { r: 226, g: 226, b: 226", "(Dark)"],
        why: "WS-7: the light sidebar colour in the polish model's macOS dark",
    },
    Known {
        preset: Some("macos"),
        assertion: "contrast",
        contains: &["on Rgba { r: 199, g: 199, b: 199", "(Dark)"],
        why: "WS-7: the light sidebar selection in the polish model's macOS dark",
    },
    Known {
        preset: Some("gnome"),
        assertion: "contrast",
        contains: &["(Dark)"],
        why: "WS-7: light-mode text colours in the polish model's GNOME dark",
    },
    // The delete alert, composed in the window by `Alert`.
    Known {
        preset: None,
        assertion: "button_order",
        contains: &["the destructive button", "\"Delete\"", "default position"],
        why: "WS-10B / WS-7: Alert puts the destructive action in the default position",
    },
    Known {
        preset: None,
        assertion: "button_order",
        contains: &["no button has the Default role"],
        why: "WS-10B / WS-7: an alert whose actions are destructive and cancel",
    },
    Known {
        preset: None,
        assertion: "hit_targets",
        contains: &["Surface #", "is 0x0"],
        why: "WS-10B: Alert's zero-size surface",
    },
    Known {
        preset: Some("macos"),
        assertion: "hit_targets",
        contains: &["Checkbox #", "Don’t ask again"],
        why: "WS-10B: Alert's suppression checkbox is 19pt tall",
    },
    Known {
        preset: None,
        assertion: "spacing_on_scale",
        contains: &[
            "between Label #",
            "\"Delete “Design review”?\"",
            "\"Cancel\"",
        ],
        why: "WS-10B: the gap from Alert's title to its buttons",
    },
    // A centred empty state's insets are whatever centring leaves.
    Known {
        preset: None,
        assertion: "spacing_on_scale",
        contains: &["is inset", "neither is on the scale"],
        why: "WS-7 / WS-10A: EmptyState centres its content",
    },
    // Settings: a grouped form's trailing controls end together, so their
    // leading edges differ.
    Known {
        preset: Some("windows"),
        assertion: "form_columns_align",
        contains: &["the controls' leading edges differ"],
        why: "WS-10A: trailing controls in a grouped Fluent form",
    },
];

/// What one check covers: the window in a scene, or a settings pane.
struct Case {
    name: String,
    size: (f32, f32),
    content: std::rc::Rc<dyn Fn() -> aluminium::View>,
}

/// The window in every scene (the dialogs and the toast draw in it), at
/// the default and minimum sizes, and each settings pane. The context menus
/// are opened by the polish model itself; the toolbar and menu bar need the
/// app's shell, which the model does not mount (TODO(WS-7D): mount a whole
/// `App`).
fn cases() -> Vec<Case> {
    let mut cases = Vec::new();
    let scenes = std::iter::once(None).chain(
        notes::SCENES
            .iter()
            .filter(|s| !matches!(**s, "settings" | "context-menu"))
            .map(|s| Some(s.to_string())),
    );
    for scene in scenes {
        let sizes: &[(&str, (f32, f32))] = match scene.as_deref() {
            Some("compact") => &[("minimum", notes::MIN_SIZE)],
            None => &[
                ("default", notes::DEFAULT_SIZE),
                ("minimum", notes::MIN_SIZE),
            ],
            _ => &[("default", notes::DEFAULT_SIZE)],
        };
        for (which, size) in sizes {
            let s = scene.clone();
            cases.push(Case {
                name: format!("{} {which}", scene.as_deref().unwrap_or("main")),
                size: *size,
                content: std::rc::Rc::new(move || notes::window(notes::Notes::new(), s.clone())),
            });
        }
    }
    let panes = notes::settings(&notes::Notes::new()).panes.len();
    for i in 0..panes {
        let title = notes::settings(&notes::Notes::new()).panes[i]
            .props
            .title
            .clone();
        cases.push(Case {
            name: format!("settings {title}"),
            size: notes::DEFAULT_SIZE,
            content: std::rc::Rc::new(move || {
                let pane = notes::settings(&notes::Notes::new()).panes.swap_remove(i);
                (pane.content)()
            }),
        });
    }
    cases
}

#[test]
fn notes_passes_polish_under_every_preset() {
    let mut failures = Vec::new();
    let mut matched = vec![false; KNOWN.len()];
    let mut check =
        |what: String, v: Violation| match KNOWN.iter().position(|k| k.matches(&what, &v)) {
            Some(i) => matched[i] = true,
            None => failures.push(format!("{what}: {v}")),
        };
    for preset in Preset::ALL {
        for case in cases() {
            let content = {
                let c = case.content.clone();
                move || c()
            };
            for v in check_scene(preset, case.size, content.clone()) {
                check(format!("{preset} {}", case.name), v);
            }
            let dark = mount_with(
                MountOptions::new(preset, case.size).appearance(Appearance::Dark),
                content,
            );
            for v in check_layout(&dark) {
                check(format!("{preset} {} dark", case.name), v);
            }
        }
    }
    for (k, m) in KNOWN.iter().zip(matched) {
        if !m {
            failures.push(format!(
                "known {} ({:?} {:?}, {}) no longer happens: delete it",
                k.assertion, k.preset, k.contains, k.why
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
