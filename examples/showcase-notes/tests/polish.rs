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

use aluminium::headless::HeadlessUi;
use aluminium::Appearance;
use aluminium_testkit::polish::{
    check_layout, check_scene, mount_with, MountOptions, Preset, PresetMetrics, Violation,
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
    // In dark, the polish model draws the boxed list's last row on #404040
    // (macOS) or #424242 (GNOME), where the secondary label (white at 55%)
    // is 4.41:1 or 4.33:1. Only those two subtitles (the last row of the
    // Work list and of the search results) on those colours. The app
    // colours text only with tokens; the boxed style goes with
    // ListStyle::Pane (TODO(WS-10B2) in main.rs).
    Known {
        preset: Some("macos"),
        assertion: "contrast",
        contains: &[
            "\"2 Nov · Ship wave 4. ",
            "text Rgba { r: 255, g: 255, b: 255, a: 140 } on Rgba { r: 64, g: 64, b: 64, a: 255 }",
            "(Dark)",
        ],
        why: "WS-9D: the boxed list's last row in the polish model's macOS dark",
    },
    Known {
        preset: Some("macos"),
        assertion: "contrast",
        contains: &[
            "\"Mon · Draft of the 0.4 notes: ",
            "text Rgba { r: 255, g: 255, b: 255, a: 140 } on Rgba { r: 64, g: 64, b: 64, a: 255 }",
            "(Dark)",
        ],
        why: "WS-9D: the boxed list's last row in the polish model's macOS dark",
    },
    Known {
        preset: Some("gnome"),
        assertion: "contrast",
        contains: &[
            "\"2 Nov · Ship wave 4. ",
            "text Rgba { r: 255, g: 255, b: 255, a: 140 } on Rgba { r: 66, g: 66, b: 66, a: 255 }",
            "(Dark)",
        ],
        why: "WS-9D: the boxed list's last row in the polish model's GNOME dark",
    },
    Known {
        preset: Some("gnome"),
        assertion: "contrast",
        contains: &[
            "\"Mon · Draft of the 0.4 notes: ",
            "text Rgba { r: 255, g: 255, b: 255, a: 140 } on Rgba { r: 66, g: 66, b: 66, a: 255 }",
            "(Dark)",
        ],
        why: "WS-9D: the boxed list's last row in the polish model's GNOME dark",
    },
    // A centred empty state's insets are whatever centring leaves.
    Known {
        preset: None,
        assertion: "spacing_on_scale",
        contains: &["is inset", "neither is on the scale"],
        why: "WS-7 / WS-10A: EmptyState centres its content",
    },
];

/// What one check covers: the window in a scene, or a settings pane.
struct Case {
    name: String,
    size: (f32, f32),
    content: std::rc::Rc<dyn Fn() -> aluminium::View>,
    /// Text the case must show, so a scene that stops reaching its state
    /// (the toast gone, say) fails here rather than passing on less.
    shows: Option<&'static str>,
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
                shows: match scene.as_deref() {
                    Some("delete-toast") => Some("Note moved to Trash"),
                    _ => None,
                },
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
            shows: None,
        });
    }
    cases
}

#[test]
fn notes_passes_polish_under_every_preset() {
    let mut failures = Vec::new();
    let mut matched = vec![false; KNOWN.len()];
    let mut missing = Vec::new();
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
            if let Some(text) = case.shows {
                if !dark.nodes.iter().any(|n| n.visible && n.text == text) {
                    missing.push(format!("{preset} {}: {text:?} is not shown", case.name));
                }
            }
        }
    }
    failures.extend(missing);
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

/// The app's window under `preset`, after `then`.
fn assembled(preset: Preset, then: impl FnOnce(&notes::Notes)) -> HeadlessUi {
    let state = notes::Notes::new();
    let app = notes::app_in(state.clone(), None).theme(preset.theme());
    let mut ui = HeadlessUi::with_metrics(app, PresetMetrics::new(preset));
    then(&state);
    ui.flush();
    ui
}

/// The frame of the label showing `text`, the furthest right if several.
fn label(ui: &HeadlessUi, text: &str) -> aluminium::Rect {
    ui.widgets
        .iter()
        .filter(|(id, w)| {
            w.kind == aluminium::WidgetKind::Label && w.text == text && !ui.is_hidden(**id)
        })
        .map(|(id, _)| ui.absolute_frame(*id))
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap_or_else(|| panic!("{text:?} is shown"))
}

/// POL-G21: the heading over the notes starts where the rows' text does.
#[test]
fn the_lists_heading_starts_at_its_rows_text() {
    for preset in Preset::ALL {
        let ui = assembled(preset, |_| ());
        assert_eq!(
            label(&ui, "Work").x,
            label(&ui, "Release notes").x,
            "{preset}"
        );
    }
}

/// POL-G20: the note's title and body are one document on the page: no
/// frame round either, and one text edge at both sides.
#[test]
fn a_notes_title_and_body_share_their_edges() {
    for preset in Preset::ALL {
        let ui = assembled(preset, |_| ());
        let of = |id: &str| {
            let id = ui.find_by_test_id(id).expect(id);
            let f = ui.absolute_frame(id);
            (ui.widget(id).chrome.borderless, f.x, f.x + f.width)
        };
        let (title, body) = (of("editor.title"), of("editor.body"));
        assert!(title.0 && body.0, "{preset}: no editor frames");
        // The frames differ by what the platform's own text insets do.
        let (title_margin, body_margin) = notes::editor_text_margins(preset.theme().idiom.platform);
        assert_eq!(
            (title.1 - title_margin, title.2 + title_margin),
            (body.1 - body_margin, body.2 + body_margin),
            "{preset}"
        );
    }
}

/// How near two empty states' tops must be. The headless measurer's lines
/// are up to 3 points taller than the theme's, which the editor's pane goes
/// by: the heading's and the search field's, and half of each shows. Without
/// the fix they are 10 apart and more.
const NEAR: f32 = 3.0;

/// POL-G22: two empty panes beside each other have their icons, and the
/// titles under them, at one height, also with the search bar open.
#[test]
fn empty_panes_line_up() {
    for preset in Preset::ALL {
        for searching in [false, true] {
            let ui = assembled(preset, |state| {
                state.place.set(Some(notes::Place::Folder(notes::TRASH)));
                state.selected.set(None);
                state.search_bar.set(searching);
            });
            let mut icons: Vec<aluminium::Rect> = ui
                .widgets
                .iter()
                .filter(|(id, w)| w.kind == aluminium::WidgetKind::Image && !ui.is_hidden(**id))
                .map(|(id, _)| ui.absolute_frame(*id))
                .collect();
            icons.sort_by(|a, b| a.width.total_cmp(&b.width));
            let [.., a, b] = icons[..] else {
                panic!("{preset}: two icons")
            };
            let of = format!("{preset}, search bar: {searching}");
            assert!(
                (a.y - b.y).abs() <= NEAR,
                "{of}: icons at {} and {}",
                a.y,
                b.y
            );
            let (list, editor) = (label(&ui, "No Notes"), label(&ui, "No Note Selected"));
            assert!(
                (list.y - editor.y).abs() <= NEAR,
                "{of}: titles at {} and {}",
                list.y,
                editor.y
            );
        }
    }
}
