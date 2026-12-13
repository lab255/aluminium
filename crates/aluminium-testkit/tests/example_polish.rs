//! The seven small examples pass the `polish` assertions
//! (`DESIGN_SYSTEM.md` §9.1) headless under each platform's design system
//! (WS-11 Phase B acceptance). Each example's window is mounted at its
//! default and its minimum size, in light and dark, and checked with
//! [`check_scene`] / [`check_layout`]: no clipped text (also at 200%
//! text), hit targets, the pixel grid at four scales, button order and
//! contrast.
//!
//! The geometry assertions find their nodes by polish tags, which the
//! polish model reads from test identifiers only, while components keep
//! theirs as core-only metadata ([`UiCore::polish_tag`]) and `Page` and
//! `VStack` set none. So [`tagged`] adds them here: the core's tags, read
//! back from a second core built from the same view (widget ids are
//! assigned in creation order, so they match), and `page.content` on a
//! page's content. [`window_margin`] and [`form_columns_align`] then run
//! on the tagged layout, and each example must give them nodes to check.
//! (`leading_edges_align` and `spacing_on_scale` need `vstack.*` tags,
//! which core does not set: the first runs but finds no stacks; the
//! second is left out, since `page.content` alone, on a flat native tree,
//! would group a surface's contents with the page's.)
//!
//! Failures that belong to another workstream are listed in [`KNOWN`] and
//! [`WAIVERS`], each with its owner and reason; every entry must still
//! match a violation, so it is deleted when the fix lands (as with the
//! conformance expected-fail lists). A contrast waiver names the exact
//! preset, appearance, colour pair and elements, so any other pair fails.
//!
//! Also checks that every capture scene the examples supply for the visual
//! snapshots runs headless.

use aluminium_core::headless::headless_capabilities;
use aluminium_core::prelude::*;
use aluminium_core::theme::Platform;
use aluminium_core::{
    Appearance, HeuristicMeasurer, NativeParent, UiCore, WidgetKind, WindowAppearance,
};
use aluminium_testkit::examples::{capture_scenes, Example};
use aluminium_testkit::polish::{
    check_layout, check_scene, form_columns_align, leading_edges_align, mount_with, window_margin,
    Layout, MountOptions, Preset, Tag, Violation,
};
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

/// Known failures other than contrast (see [`WAIVERS`]), by owner.
///
/// * `spacing_on_scale` between crud's list and the empty state below it
///   in the compact layout (WS-7): the gap is the stack's `Space::Group`
///   plus the `EmptyState`'s own `Space::Group` padding, but the empty
///   state's column is not a native view, so the polish model sees one
///   off-scale gap. It needs the frames of layout-only containers (found
///   once the polish mount read the components' own `.polish_tag`s).
/// * `no_clipped_text` on colors' "Web safe" help under Windows at the
///   minimum width (WS-10B, #46's settings cards): the help below the
///   switch wraps to two lines, but its card row is laid out one line tall.
/// * `no_clipped_text` on temperature's "Fahrenheit" label at 200% text and
///   the minimum width (WS-11B): the word is wider than the label column
///   leaves it.
/// * `hit_targets` on the segmented control's segments (WS-2 / WS-7): each
///   segment is a clickable surface 23pt tall inside the 32pt (Fluent) or
///   34pt (GNOME) control, which is the hit target.
/// * `no_clipped_text` in crud's list at 200% text (WS-10): a `ListRow`
///   title neither wraps nor truncates, so a long name runs past the
///   sidebar.
/// * `window_margin` on counter's centred content (WS-7): the page's
///   growing, centring `VStack` is not a native view, so the assertion
///   takes the content's union (centred in the page) for the page's edge.
///   It needs the stack's frame (`vstack.*` tags, which core does not set).
/// * `window_margin` on crud under GNOME at its default width (WS-7 /
///   WS-10): `Page` clamps its content to the preset's 600pt and centres
///   it, which the assertion does not allow for (and `Page` has no way to
///   opt a sidebar layout out of the clamp).
/// * Labels 2pt (their AppKit alignment inset) off the edge (core layout,
///   alignment rects, WS-10): a primitive outsets only its direct
///   children, and only on its cross axis, so a label leading a row
///   (tictactoe's score line) or in a stacked form's cell (temperature at
///   its minimum width) keeps its frame, not its text, on the edge:
///   `window_margin` and `form_columns_align` measure the text.
const KNOWN: &[Known] = &[
    Known {
        example: "colors-rs",
        assertion: "no_clipped_text",
        contains: "\"Snaps each channel to a multiple of 51.\" [[40,286 256x16]]",
    },
    Known {
        example: "crud-rs",
        assertion: "spacing_on_scale",
        contains: "\"No Contact Selected\"",
    },
    Known {
        example: "temperature-rs",
        assertion: "no_clipped_text",
        contains: "the word \"Fahrenheit\"",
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
    Known {
        example: "counter-rs",
        assertion: "window_margin",
        contains: "window 1: the content's",
    },
    Known {
        example: "crud-rs",
        assertion: "window_margin",
        contains: "leading inset is 20, not exactly the window margin 12",
    },
    Known {
        example: "tictactoe-rs",
        assertion: "window_margin",
        contains: "leading inset is 22, not exactly the window margin 20",
    },
    Known {
        example: "tictactoe-rs",
        assertion: "window_margin",
        contains: "leading inset is 26, not exactly the window margin 24",
    },
    Known {
        example: "tictactoe-rs",
        assertion: "window_margin",
        contains: "leading inset is 14, not exactly the window margin 12",
    },
    Known {
        example: "temperature-rs",
        assertion: "form_columns_align",
        contains: "(stacked): the labels' and controls' leading edges differ",
    },
];

/// A contrast failure another workstream owns: under `preset` in
/// `appearance`, text of exactly the colour `text` on exactly `on`
/// (RGBA), for these (example, element text) pairs only.
struct Waiver {
    preset: Preset,
    appearance: Appearance,
    text: [u8; 4],
    on: [u8; 4],
    why: &'static str,
    elements: &'static [(&'static str, &'static str)],
}

/// The platforms' own secondary label (black at 50%, 44% on GNOME) on
/// their window and list backgrounds: 3.2–4.0:1. A native exception
/// (`Theme::contrast_issues` waives it; the layout check has no waiver
/// yet, owner WS-7).
const NATIVE_SECONDARY: &str =
    "native secondary label (WS-7: layout check lacks the native waiver)";
/// White on the system accent (#007AFF, #0A84FF in dark): 4.0:1 and
/// 3.7:1, the platforms' own prominent buttons. A native exception, as
/// above.
const NATIVE_ACCENT: &str =
    "native white on the system accent (WS-7: layout check lacks the native waiver)";
/// Contrast waivers, exact to the colour pair and element.
const WAIVERS: &[Waiver] = &[
    Waiver {
        preset: Preset::Gnome,
        appearance: Appearance::Dark,
        text: [255, 255, 255, 255],
        on: [10, 132, 255, 255],
        // 3.65:1
        why: NATIVE_ACCENT,
        elements: &[
            ("calc-rs", "+"),
            ("calc-rs", "="),
            ("calc-rs", "×"),
            ("calc-rs", "÷"),
            ("calc-rs", "−"),
        ],
    },
    Waiver {
        preset: Preset::Gnome,
        appearance: Appearance::Light,
        text: [0, 0, 0, 112],
        on: [250, 250, 250, 255],
        // 3.22:1
        why: NATIVE_SECONDARY,
        elements: &[
            ("colors-rs", "Snaps each channel to a multiple of 51."),
            ("colors-rs", "rgb(58, 123, 213)"),
            ("crud-rs", "Select a contact to edit it."),
            ("tictactoe-rs", "X 0 · O 0 · Draws 0"),
            ("todo-rs", "0 todos left"),
        ],
    },
    Waiver {
        preset: Preset::Gnome,
        appearance: Appearance::Light,
        text: [0, 0, 0, 112],
        on: [255, 255, 255, 255],
        // 3.23:1
        why: NATIVE_SECONDARY,
        elements: &[("todo-rs", "Add a task above to get started.")],
    },
    Waiver {
        preset: Preset::Gnome,
        appearance: Appearance::Light,
        text: [255, 255, 255, 255],
        on: [0, 122, 255, 255],
        // 4.02:1
        why: NATIVE_ACCENT,
        elements: &[
            ("calc-rs", "+"),
            ("calc-rs", "="),
            ("calc-rs", "×"),
            ("calc-rs", "÷"),
            ("calc-rs", "−"),
        ],
    },
    Waiver {
        preset: Preset::MacOS,
        appearance: Appearance::Dark,
        text: [255, 255, 255, 255],
        on: [10, 132, 255, 255],
        // 3.65:1
        why: NATIVE_ACCENT,
        elements: &[
            ("calc-rs", "+"),
            ("calc-rs", "="),
            ("calc-rs", "×"),
            ("calc-rs", "÷"),
            ("calc-rs", "−"),
        ],
    },
    Waiver {
        preset: Preset::MacOS,
        appearance: Appearance::Light,
        text: [0, 0, 0, 128],
        on: [236, 236, 236, 255],
        // 3.84:1
        why: NATIVE_SECONDARY,
        elements: &[
            ("colors-rs", "Snaps each channel to a multiple of 51."),
            ("colors-rs", "rgb(58, 123, 213)"),
            ("crud-rs", "Select a contact to edit it."),
            ("tictactoe-rs", "X 0 · O 0 · Draws 0"),
            ("todo-rs", "0 todos left"),
        ],
    },
    Waiver {
        preset: Preset::MacOS,
        appearance: Appearance::Light,
        text: [0, 0, 0, 128],
        on: [255, 255, 255, 255],
        // 4.00:1
        why: NATIVE_SECONDARY,
        elements: &[("todo-rs", "Add a task above to get started.")],
    },
    Waiver {
        preset: Preset::MacOS,
        appearance: Appearance::Light,
        text: [255, 255, 255, 255],
        on: [0, 122, 255, 255],
        // 4.02:1
        why: NATIVE_ACCENT,
        elements: &[
            ("calc-rs", "+"),
            ("calc-rs", "="),
            ("calc-rs", "×"),
            ("calc-rs", "÷"),
            ("calc-rs", "−"),
        ],
    },
    Waiver {
        preset: Preset::Windows,
        appearance: Appearance::Dark,
        text: [255, 255, 255, 255],
        on: [10, 132, 255, 255],
        // 3.65:1
        why: NATIVE_ACCENT,
        elements: &[
            ("calc-rs", "+"),
            ("calc-rs", "="),
            ("calc-rs", "×"),
            ("calc-rs", "÷"),
            ("calc-rs", "−"),
        ],
    },
    Waiver {
        preset: Preset::Windows,
        appearance: Appearance::Light,
        text: [0, 0, 0, 128],
        on: [243, 243, 243, 255],
        // 3.92:1
        why: NATIVE_SECONDARY,
        elements: &[
            ("colors-rs", "Snaps each channel to a multiple of 51."),
            ("colors-rs", "rgb(58, 123, 213)"),
            ("crud-rs", "Select a contact to edit it."),
            ("tictactoe-rs", "X 0 · O 0 · Draws 0"),
            ("todo-rs", "0 todos left"),
        ],
    },
    Waiver {
        preset: Preset::Windows,
        appearance: Appearance::Light,
        text: [0, 0, 0, 128],
        on: [251, 251, 251, 255],
        // 3.98:1
        why: NATIVE_SECONDARY,
        elements: &[("todo-rs", "Add a task above to get started.")],
    },
    Waiver {
        preset: Preset::Windows,
        appearance: Appearance::Light,
        text: [255, 255, 255, 255],
        on: [0, 122, 255, 255],
        // 4.02:1
        why: NATIVE_ACCENT,
        elements: &[
            ("calc-rs", "+"),
            ("calc-rs", "="),
            ("calc-rs", "×"),
            ("calc-rs", "÷"),
            ("calc-rs", "−"),
        ],
    },
];

/// A contrast violation's parts: the element's text, the text and
/// background colours (RGBA) and the appearance.
fn contrast_parts(message: &str) -> Option<(String, [u8; 4], [u8; 4], Appearance)> {
    let text = message
        .split_once('"')?
        .1
        .split_once("\" [[")?
        .0
        .to_string();
    let rgba = |s: &str| -> Option<[u8; 4]> {
        let body = s.split_once("Rgba {")?.1.split_once('}')?.0;
        let mut out = [0u8; 4];
        for (slot, part) in out.iter_mut().zip(body.split(',')) {
            *slot = part.split_once(':')?.1.trim().parse().ok()?;
        }
        Some(out)
    };
    let after_text = message.split_once(": text ")?.1;
    let (fg, bg) = after_text.split_once(" on ")?;
    let appearance = if message.ends_with("(Dark)") {
        Appearance::Dark
    } else {
        Appearance::Light
    };
    Some((text, rgba(fg)?, rgba(bg)?, appearance))
}

/// The waiver covering contrast violation `v` in `example` under
/// `preset`, if one does.
fn waived(example: &str, preset: Preset, v: &Violation) -> Option<usize> {
    if v.assertion != "contrast" {
        return None;
    }
    let (text, fg, bg, appearance) = contrast_parts(&v.message)?;
    WAIVERS.iter().position(|w| {
        w.preset == preset
            && w.appearance == appearance
            && w.text == fg
            && w.on == bg
            && w.elements.iter().any(|(e, t)| *e == example && *t == text)
    })
}

fn known(example: &str, v: &Violation) -> Option<usize> {
    KNOWN.iter().position(|k| {
        k.example == example && k.assertion == v.assertion && v.message.contains(k.contains)
    })
}

/// `content` mounted under `options` with the polish tags the model
/// cannot see (module docs): each widget's core tag, read back from a
/// second core built the same way, and `page.content` on what a
/// full-window page scroll view holds.
fn tagged(options: MountOptions, content: impl Fn() -> View + Clone + 'static) -> Layout {
    let mut layout = mount_with(options.clone(), content.clone());
    let appearance = match options.appearance {
        Appearance::Dark => WindowAppearance::Dark,
        _ => WindowAppearance::Light,
    };
    let (width, height) = options.size;
    let core = UiCore::new(
        App::new().theme(options.preset.theme()).window(
            Window::new("Polish", content)
                .size(width, height)
                .appearance(appearance),
        ),
    );
    core.set_measurer(HeuristicMeasurer);
    core.set_metrics(options.metrics());
    core.set_capabilities(headless_capabilities());
    let _ = core.init();
    let pages: Vec<_> = layout
        .nodes
        .iter()
        .filter(|n| n.top_level && n.kind == WidgetKind::Scroll)
        .filter(|n| {
            let w = layout.windows.iter().find(|w| w.id == n.window);
            w.is_some_and(|w| {
                n.frame.x == 0.0
                    && n.frame.y == 0.0
                    && n.frame.width == w.width
                    && n.frame.height == w.height
            })
        })
        .map(|n| n.id)
        .collect();
    for node in &mut layout.nodes {
        if let Some(tag) = core.polish_tag(node.id) {
            node.tags.extend(Tag::parse_all(tag));
        }
        if matches!(node.parent, NativeParent::ScrollContent(p) if pages.contains(&p)) {
            node.tags.extend(Tag::parse_all("page.content"));
        }
    }
    layout
}

/// How many nodes of `layout` carry a tag named `name`.
fn count_tagged(layout: &Layout, name: &str) -> usize {
    layout
        .nodes
        .iter()
        .filter(|n| n.visible && n.tags.iter().any(|t| t.name == name))
        .count()
}

/// The geometry assertions that find their nodes by tag.
fn check_geometry(layout: &Layout) -> Vec<Violation> {
    let mut all = window_margin(layout);
    all.extend(form_columns_align(layout));
    all.extend(leading_edges_align(layout));
    all
}

#[test]
fn the_rebuilt_examples_pass_polish_under_every_preset() {
    let mut failures = Vec::new();
    let mut missing = Vec::new();
    let mut matched = vec![false; KNOWN.len()];
    let mut waivers_used = vec![false; WAIVERS.len()];
    let mut check = |name: &str, preset: Preset, what: String, v: Violation| {
        if let Some(i) = waived(name, preset, &v) {
            waivers_used[i] = true;
        } else if let Some(i) = known(name, &v) {
            matched[i] = true;
        } else {
            failures.push(format!("{what}: {v}"));
        }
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
                    check(name, preset, format!("{name} {preset} {which} {size:?}"), v);
                }
                let dark = mount_with(
                    MountOptions::new(preset, size).appearance(Appearance::Dark),
                    content,
                );
                for v in check_layout(&dark) {
                    check(
                        name,
                        preset,
                        format!("{name} {preset} {which} {size:?} dark"),
                        v,
                    );
                }
                let geometry = tagged(MountOptions::new(preset, size), content);
                if count_tagged(&geometry, "page.content") == 0 {
                    missing.push(format!("{name} {preset} {which}: no page content found"));
                }
                if FORMS.contains(&name) && count_tagged(&geometry, "form.label") == 0 {
                    missing.push(format!("{name} {preset} {which}: no form labels found"));
                }
                for v in check_geometry(&geometry) {
                    check(
                        name,
                        preset,
                        format!("{name} {preset} {which} {size:?} tagged"),
                        v,
                    );
                }
            }
        }
    }
    failures.extend(missing);
    for (k, matched) in KNOWN.iter().zip(matched) {
        if !matched {
            failures.push(format!(
                "known {} failure in {} ({:?}) no longer happens: delete its entry",
                k.assertion, k.example, k.contains
            ));
        }
    }
    for (w, used) in WAIVERS.iter().zip(waivers_used) {
        if !used {
            failures.push(format!(
                "contrast waiver {} {:?} {:?} on {:?} ({}) matches nothing: delete it",
                w.preset, w.appearance, w.text, w.on, w.why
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

/// The examples whose first screen is a form.
const FORMS: [&str; 2] = ["colors-rs", "temperature-rs"];

/// The tagged geometry checks see a page: a page with no margin fails
/// `window_margin`, and the same page with its margin passes.
#[test]
fn a_page_without_its_margin_fails_the_tagged_geometry_checks() {
    let page = |margin: bool| {
        move || {
            let page = Page::new().child(VStack::new().child(Text::new("Margin")));
            View::from(if margin {
                page
            } else {
                page.margin(Insets::all(0.0))
            })
        }
    };
    for preset in Preset::ALL {
        let options = MountOptions::new(preset, (400.0, 300.0));
        let bare = tagged(options.clone(), page(false));
        assert!(
            count_tagged(&bare, "page.content") > 0,
            "{preset}: no page content"
        );
        assert!(
            window_margin(&bare)
                .iter()
                .any(|v| v.assertion == "window_margin"),
            "{preset}: a zero page margin passed"
        );
        let good = tagged(options, page(true));
        assert!(
            window_margin(&good).is_empty(),
            "{preset}: {:?}",
            window_margin(&good)
        );
    }
}

/// The form tags reach the model: a form's labels and controls are found.
#[test]
fn the_tagged_layout_finds_form_labels_and_controls() {
    let content = move || (Example::named("temperature-rs").app().windows[0].builder)();
    let layout = tagged(MountOptions::new(Preset::MacOS, (480.0, 240.0)), content);
    let labels: Vec<_> = layout
        .nodes
        .iter()
        .filter(|n| n.tags.iter().any(|t| t.name == "form.label"))
        .collect();
    assert!(!labels.is_empty());
    assert!(
        labels.iter().all(|n| n.kind == WidgetKind::Label),
        "{labels:?}"
    );
    assert!(count_tagged(&layout, "form.control") > 0);
    // Its columns align: an unpainted (transparent) form backdrop is not
    // a grouped form's rows, so the trailing-aligned macOS labels are
    // checked as a column.
    assert_eq!(form_columns_align(&layout), vec![]);
}

/// Contrast waivers are exact: text in the window's background colour
/// (1.00:1) is not waived under any preset.
#[test]
fn a_one_to_one_contrast_is_never_waived() {
    let content = || {
        View::from(Page::new().child(
            VStack::new().child(Text::new("Nothing to Do").color(ColorToken::WindowBackground)),
        ))
    };
    for preset in Preset::ALL {
        for appearance in [Appearance::Light, Appearance::Dark] {
            let layout = mount_with(
                MountOptions::new(preset, (400.0, 300.0)).appearance(appearance),
                content,
            );
            let contrast: Vec<_> = check_layout(&layout)
                .into_iter()
                .filter(|v| v.assertion == "contrast")
                .collect();
            assert!(
                !contrast.is_empty(),
                "{preset} {appearance:?}: no contrast failure"
            );
            for v in &contrast {
                for example in EXAMPLES {
                    assert_eq!(waived(example, preset, v), None, "{preset} waived {v}");
                    assert_eq!(known(example, v), None, "{preset} knows {v}");
                }
            }
        }
    }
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
