//! The seven small examples pass the `polish` assertions
//! (`DESIGN_SYSTEM.md` §9.1) headless under each platform's design system
//! (WS-11 Phase B acceptance). Each example's window is mounted at its
//! default and its minimum size, in light and dark, and checked with
//! [`check_scene`] / [`check_layout`]: no clipped text (also at 200%
//! text), hit targets, the pixel grid at four scales, button order and
//! contrast.
//!
//! The geometry assertions find their nodes by polish tags. The polish
//! model reads test identifiers and the components' core-only tags
//! ([`UiCore::polish_tag`]), but `Page` and `VStack` set none. So
//! [`tagged`] adds `page.content` on a page's content, and maps each
//! widget to its test id, from a second core built from the same view
//! (widget ids are assigned in creation order, so they match). [`window_margin`] and [`form_columns_align`] then run
//! on the tagged layout, and each example must give them nodes to check.
//!
//! `leading_edges_align` and `spacing_on_scale` need `vstack.*` tags,
//! which core does not set either, and on a flat native tree a native
//! parent is no stack (a page's content is one parent). So [`STACKS`]
//! names each example's real stacks by their items (test ids, or text),
//! and [`check_stacks`] runs the two assertions on one stack at a time,
//! with only its items tagged `vstack.item:<stack>`.
//!
//! A centred page's content is not at the margin, so `window_margin`
//! cannot see it (counter: [`KNOWN`]); [`centred_margin`] checks it
//! instead, from what the page needs when the window is too small for it.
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
    Appearance, HeuristicMeasurer, Length, Mutation, NativeParent, PlatformMetrics, Prop, UiCore,
    WidgetId, WidgetKind,
};
use aluminium_testkit::examples::{capture_scenes, Example};
use aluminium_testkit::polish::{
    check_layout, check_scene, form_columns_align, leading_edges_align, mount_with,
    spacing_on_scale, window_margin, Layout, MountOptions, Node, Preset, Tag, Violation,
};
use aluminium_testkit::{run, HeadlessTarget};
use std::collections::HashMap;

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
/// * `spacing_on_scale` above crud's empty editor at the compact minimum
///   size (WS-7): the editor's `EmptyState` is centred in the height left
///   under the list, a flexible gap the assertion does not recognise (the
///   resized mounts keep it).
/// * `hit_targets` on the segmented control's segments (WS-2 / WS-7): each
///   segment is a clickable surface 28pt (Fluent) or 30pt (GNOME) tall in
///   the 32pt or 34pt control, which is the hit target.
/// * `window_margin` on counter's leading and top edges (WS-7): the
///   page's growing, centring `VStack` is not a native view, so the
///   assertion takes the content's union (centred in the page) for the
///   page's edge. It needs the stack's frame (`vstack.*` tags, which core
///   does not set). Only those two edges are waived, and
///   [`centred_margin`] checks the margin itself.
/// * `window_margin` on crud under GNOME at its default width (WS-7 /
///   WS-10): `Page` clamps its content to the preset's 600pt and centres
///   it, which the assertion does not allow for (and `Page` has no way to
///   opt a sidebar layout out of the clamp).
const KNOWN: &[Known] = &[
    Known {
        example: "crud-rs",
        assertion: "spacing_on_scale",
        // By the label's text, not its id: a Fluent list row's selection
        // pill (5d-2) is a widget, which shifts the Windows ids.
        contains: "\"No Contact Selected\" [[",
    },
    Known {
        example: "colors-rs",
        assertion: "hit_targets",
        contains: "x28]] in window 1 is",
    },
    Known {
        example: "colors-rs",
        assertion: "hit_targets",
        contains: "x30]] in window 1 is",
    },
    Known {
        example: "counter-rs",
        assertion: "window_margin",
        contains: "window 1: the content's leading inset is",
    },
    Known {
        example: "counter-rs",
        assertion: "window_margin",
        contains: "window 1: the content's top inset is",
    },
    Known {
        example: "crud-rs",
        assertion: "window_margin",
        contains: "leading inset is 20, not exactly the window margin 12",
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

/// `content` mounted under `options`, with `page.content` on what a
/// full-window page scroll view holds (module docs), and each widget's
/// test id, read from a second core built the same way.
fn tagged(
    options: MountOptions,
    content: impl Fn() -> View + Clone + 'static,
) -> (Layout, HashMap<WidgetId, String>) {
    let mut layout = mount_with(options.clone(), content.clone());
    let core = UiCore::new(options.app(content));
    let metrics = options.metrics();
    core.set_measurer(HeuristicMeasurer::for_platform(metrics.platform()));
    core.set_metrics(metrics);
    core.set_capabilities(headless_capabilities());
    let mut test_ids = HashMap::new();
    for mutation in core.init() {
        let (id, props) = match mutation {
            Mutation::Create { id, props, .. } => (id, props),
            Mutation::SetProp { id, prop } => (id, vec![prop]),
            _ => continue,
        };
        for prop in props {
            if let Prop::AccessibilityIdentifier(test_id) = prop {
                test_ids.insert(id, test_id);
            }
        }
    }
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
        if matches!(node.parent, NativeParent::ScrollContent(p) if pages.contains(&p)) {
            node.tags.extend(Tag::parse_all("page.content"));
        }
    }
    (layout, test_ids)
}

/// A stack an example lays out: its items, each a test id (a trailing
/// `*` matches a prefix) or, for an example without test ids, its text.
struct Stack {
    example: &'static str,
    name: &'static str,
    items: &'static [&'static str],
    /// Its items share a leading edge (a leading or stretching vertical
    /// stack); centred stacks and grids only keep their spacing.
    leading: bool,
}

/// The examples' stacks, checked by [`check_stacks`].
const STACKS: &[Stack] = &[
    // The display: the pending expression over the value.
    Stack {
        example: "calc-rs",
        name: "display",
        items: &["pending", "display"],
        leading: true,
    },
    // The keypad: five rows of four keys.
    Stack {
        example: "calc-rs",
        name: "keypad",
        items: &["key-*"],
        leading: false,
    },
    // The count over its row of buttons, centred.
    Stack {
        example: "counter-rs",
        name: "count",
        items: &["0", "−1", "Reset", "+1"],
        leading: false,
    },
    // The 3×3 board.
    Stack {
        example: "tictactoe-rs",
        name: "board",
        items: &["cell-*"],
        leading: false,
    },
];

/// Whether `node` (with test id `test_id`) is one of `stack`'s items.
fn in_stack(stack: &Stack, node: &Node, test_id: Option<&str>) -> bool {
    stack.items.iter().any(|item| match item.strip_suffix('*') {
        Some(prefix) => test_id.is_some_and(|t| t.starts_with(prefix)),
        None => test_id == Some(*item) || (test_id.is_none() && node.text == *item),
    })
}

/// `spacing_on_scale` (and, for a leading stack, `leading_edges_align`)
/// on each of `example`'s [`STACKS`], one at a time: only that stack's
/// items are tagged, `vstack.item:<name>`. A stack with fewer than two
/// visible items is reported, since then nothing is checked.
fn check_stacks(
    example: &str,
    layout: &Layout,
    test_ids: &HashMap<WidgetId, String>,
) -> Vec<Violation> {
    STACKS
        .iter()
        .filter(|s| s.example == example)
        .flat_map(|stack| check_stack(stack, layout, test_ids))
        .collect()
}

/// [`check_stacks`] for one stack.
fn check_stack(
    stack: &Stack,
    layout: &Layout,
    test_ids: &HashMap<WidgetId, String>,
) -> Vec<Violation> {
    let mut out = Vec::new();
    let mut only = layout.clone();
    let mut members = 0;
    for node in &mut only.nodes {
        let item = in_stack(stack, node, test_ids.get(&node.id).map(String::as_str));
        node.tags = if item {
            Tag::parse_all(&format!("vstack.item:{}", stack.name))
        } else {
            Vec::new()
        };
        members += usize::from(item && node.visible);
    }
    if members < 2 {
        out.push(Violation {
            assertion: "stacks",
            message: format!("stack {:?}: {members} visible items found", stack.name),
        });
    }
    out.extend(spacing_on_scale(&only));
    if stack.leading {
        out.extend(leading_edges_align(&only));
    }
    out
}

/// A centred page keeps its margin (which `window_margin` cannot see:
/// [`KNOWN`]): mounted in a window too small for it, the page's scroll
/// view holds exactly the content plus the window margin at the sides
/// and the block margin above and below (`Space::WindowMarginBlock`: 24
/// on GNOME, where the sides are 12; the same as the sides elsewhere).
fn centred_margin(content: impl Fn() -> View + Clone + 'static, preset: Preset) -> Vec<String> {
    let (layout, _) = tagged(MountOptions::new(preset, (40.0, 40.0)), content);
    let margin = layout.theme.space(Space::WindowMargin);
    let block = layout.theme.space(Space::WindowMarginBlock);
    let mut out = Vec::new();
    for scroll in layout
        .nodes
        .iter()
        .filter(|n| n.top_level && n.kind == WidgetKind::Scroll)
    {
        let frames = layout.nodes.iter().filter(|n| {
            n.visible && matches!(n.parent, NativeParent::ScrollContent(p) if p == scroll.id)
        });
        let Some((x0, y0, x1, y1)) = frames.fold(None, |acc, n| {
            let f = n.frame;
            let (x0, y0, x1, y1) = acc.unwrap_or((f32::MAX, f32::MAX, f32::MIN, f32::MIN));
            Some((
                x0.min(f.x),
                y0.min(f.y),
                x1.max(f.x + f.width),
                y1.max(f.y + f.height),
            ))
        }) else {
            out.push(format!("{preset}: the page holds nothing"));
            continue;
        };
        let (w, h) = scroll.content_size.unwrap_or((0.0, 0.0));
        let (around_x, around_y) = ((w - (x1 - x0)) / 2.0, (h - (y1 - y0)) / 2.0);
        if (around_x - margin).abs() > 0.01 || (around_y - block).abs() > 0.01 {
            out.push(format!(
                "{preset}: the page keeps {around_x} x {around_y} around its content \
                 (scroll content {w}x{h}), not the window margin {margin} x {block}"
            ));
        }
    }
    out
}

/// The examples whose page centres its content.
const CENTRED: [&str; 1] = ["counter-rs"];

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
                let (geometry, test_ids) = tagged(MountOptions::new(preset, size), content);
                if count_tagged(&geometry, "page.content") == 0 {
                    missing.push(format!("{name} {preset} {which}: no page content found"));
                }
                if FORMS.contains(&name) && count_tagged(&geometry, "form.label") == 0 {
                    missing.push(format!("{name} {preset} {which}: no form labels found"));
                }
                let mut geometry_violations = check_geometry(&geometry);
                geometry_violations.extend(check_stacks(name, &geometry, &test_ids));
                for v in geometry_violations {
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
    for name in CENTRED {
        for preset in Preset::ALL {
            let content = move || (Example::named(name).app().windows[0].builder)();
            failures.extend(
                centred_margin(content, preset)
                    .into_iter()
                    .map(|f| format!("{name} centred margin: {f}")),
            );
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
        let (bare, _) = tagged(options.clone(), page(false));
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
        let (good, _) = tagged(options, page(true));
        assert!(
            window_margin(&good).is_empty(),
            "{preset}: {:?}",
            window_margin(&good)
        );
    }
}

/// The stack checks measure real gaps: calc's display stack with its
/// items 7pt apart (off every preset's scale) fails `spacing_on_scale`,
/// and at its `Related` spacing passes.
#[test]
fn an_off_scale_gap_in_calcs_display_fails_its_stack() {
    let display = |spacing: Length| {
        move || {
            Page::new()
                .child(
                    VStack::new()
                        .spacing(spacing)
                        .child(Text::new("12 +").test_id("pending"))
                        .child(
                            Text::new("3")
                                .text_style(TextRole::LargeTitle)
                                .test_id("display"),
                        ),
                )
                .into()
        }
    };
    let stack = STACKS
        .iter()
        .find(|s| s.example == "calc-rs" && s.name == "display")
        .unwrap();
    for preset in Preset::ALL {
        let options = MountOptions::new(preset, (320.0, 200.0));
        let (bad, ids) = tagged(options.clone(), display(Length::from(7.0)));
        let found = check_stack(stack, &bad, &ids);
        assert!(
            found
                .iter()
                .any(|v| v.assertion == "spacing_on_scale" && v.message.contains("gap of 7")),
            "{preset}: a 7pt gap passed: {found:?}"
        );
        let (good, ids) = tagged(options, display(Space::Related.into()));
        assert_eq!(check_stack(stack, &good, &ids), vec![], "{preset}");
    }
}

/// A stack check that finds fewer than two items fails, so a renamed
/// test id cannot turn it off.
#[test]
fn a_stack_without_its_items_fails() {
    let stack = STACKS.iter().find(|s| s.name == "keypad").unwrap();
    let (layout, ids) = tagged(MountOptions::new(Preset::MacOS, (320.0, 200.0)), || {
        Page::new().child(Text::new("No keys")).into()
    });
    assert!(check_stack(stack, &layout, &ids)
        .iter()
        .any(|v| v.assertion == "stacks"));
}

/// Counter's waiver covers only where its centred content sits:
/// [`centred_margin`] fails the same centred page without its margin and
/// passes it with.
#[test]
fn a_centred_page_without_its_margin_fails() {
    let page = |margin: bool| {
        move || {
            let page = Page::new().child(
                VStack::new()
                    .grow()
                    .align(Align::Center)
                    .justify(Justify::Center)
                    .spacing(Space::Group)
                    .child(Text::new("0").text_style(TextRole::LargeTitle))
                    .child(
                        HStack::new()
                            .spacing(Space::Button)
                            .child(Button::new("−1"))
                            .child(Button::new("Reset"))
                            .child(Button::new("+1")),
                    ),
            );
            View::from(if margin {
                page
            } else {
                page.margin(Insets::all(0.0))
            })
        }
    };
    for preset in Preset::ALL {
        assert!(
            !centred_margin(page(false), preset).is_empty(),
            "{preset}: a zero margin passed"
        );
        assert_eq!(centred_margin(page(true), preset), Vec::<String>::new());
    }
}

/// The form tags reach the model: a form's labels and controls are found.
#[test]
fn the_tagged_layout_finds_form_labels_and_controls() {
    let content = move || (Example::named("temperature-rs").app().windows[0].builder)();
    let (layout, _) = tagged(MountOptions::new(Preset::MacOS, (480.0, 240.0)), content);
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

/// Every text on a selected list row reads on the row's fill (4.5:1) in
/// each high-contrast visual scene, under every preset, light and dark
/// (review r1 #4). The theme's token pairs (`CONTRAST_PAIRS`) hold the
/// selection's own text to the selection; this catches a role an app or
/// a component puts on a selected row that does not follow it, such as a
/// count in the secondary colour.
#[test]
fn a_selected_rows_texts_read_on_the_selection_under_more_contrast() {
    use aluminium_core::AccessibilityRole;
    use aluminium_testkit::polish::{contrast_ratio, PresetMetrics};
    use aluminium_testkit::visual::scenes;
    let mut failures = Vec::new();
    let mut rows = 0;
    let all = scenes::all().expect("the visual scenes load");
    for scene in all.iter().filter(|s| s.name().ends_with("-high-contrast")) {
        for preset in Preset::ALL {
            for appearance in [Appearance::Light, Appearance::Dark] {
                let scenario = scene.scenario();
                let mut target = HeadlessTarget::with_metrics(
                    scenario.app(),
                    scenario.reference_capabilities(),
                    std::rc::Rc::new(PresetMetrics::new(preset)),
                );
                if appearance == Appearance::Dark {
                    let mut switch = scene.scenario();
                    switch.steps.clear();
                    let switch = switch.system_appearance(appearance);
                    run(&switch, &mut target).expect("the appearance switches");
                }
                run(&scenario, &mut target).expect("the scene runs");
                let ui = &target.ui;
                for (&row, w) in &ui.widgets {
                    if w.a11y_role != Some(AccessibilityRole::ListItem)
                        || !w.chrome.a11y_selected
                        || ui.is_hidden(row)
                    {
                        continue;
                    }
                    // An opaque selection (the system's, under high
                    // contrast); a translucent fill's colour depends on
                    // what is behind it, which the contrast check over
                    // the whole layout covers.
                    let Some(fill) = w.background.filter(|b| b.a == 255) else {
                        continue;
                    };
                    rows += 1;
                    let r = ui.absolute_frame(row);
                    for (&id, t) in &ui.widgets {
                        if t.kind != WidgetKind::Label || t.text.is_empty() || ui.is_hidden(id) {
                            continue;
                        }
                        let f = ui.absolute_frame(id);
                        let (x, y) = (f.x + f.width / 2.0, f.y + f.height / 2.0);
                        if x < r.x || x > r.x + r.width || y < r.y || y > r.y + r.height {
                            continue;
                        }
                        let Some(color) = t.text_color else { continue };
                        let ratio = contrast_ratio(color, fill);
                        if ratio < 4.5 {
                            failures.push(format!(
                                "{} {preset} {appearance:?}: {:?} {color:?} on {fill:?} \
                                 is {ratio:.2}:1",
                                scene.name(),
                                t.text
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(rows > 0, "the high-contrast scenes show a selected row");
    assert!(
        failures.is_empty(),
        "{} texts do not read on their selection:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
