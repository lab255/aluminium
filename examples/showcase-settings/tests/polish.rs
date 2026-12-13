//! The Settings showcase under the three platform presets, headless
//! (`WAVE4B.md` §3.4 acceptance): every pane passes the polish assertions
//! (`spacing_on_scale`, `window_margin`, `form_columns_align`,
//! `no_clipped_text` also at 200% text, `hit_targets`, `pixel_grid`,
//! `contrast`), and the grouped rows follow the preset's row metrics.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod settings;

use aluminium::headless::HeadlessUi;
use aluminium_testkit::polish::{self, Preset};
use settings::{Pane, Prefs};

/// The window's default size (`WAVE4B.md` §3.4).
const SIZE: (f32, f32) = (820.0, 600.0);

/// Findings that are not this app's to fix: `(preset or "*", assertion,
/// substring of the message)`, each with its reason and owner. Every
/// finding must match one, and every entry must still match a finding (so
/// a fixed one is removed from here).
const KNOWN: &[(&str, &str, &str, &str)] = &[
    // `ColorToken::SecondaryLabel` (help, footers, trailing values) is the
    // platform's secondary label colour; its static stand-in (black at
    // 50%, 44% on GNOME) is 3.2:1 to 4.0:1 on the group backgrounds. The
    // testkit's own settings scene has the same finding.
    (
        "*",
        "contrast",
        "Rgba { r: 0, g: 0, b: 0, a: 128 }",
        "WS-9D / WS-2",
    ),
    (
        "gnome",
        "contrast",
        "Rgba { r: 0, g: 0, b: 0, a: 112 }",
        "WS-9D / WS-2",
    ),
    // The preview's prominent button: `OnAccent` on the macOS blue accent
    // is 4.02:1 under every preset's stand-in (WAVE4B.md §2.4: on_accent).
    ("*", "contrast", "\"Button\"", "WS-9D"),
    // The themed `Segmented` (Windows and GNOME presets) draws 23pt
    // segments, under those platforms' 32pt and 34pt minimum targets.
    ("windows", "hit_targets", "x23]", "WS-2C"),
    ("gnome", "hit_targets", "x23]", "WS-2C"),
    // The polish mount has no `App::commands`, so a command button shows
    // its id: at 200% text in the 420pt window, "diagnostics.cancel" (18
    // characters) needs more than the button's 213-247pt, which the
    // title "Cancel Export" (13) does not.
    (
        "*",
        "no_clipped_text",
        "\"diagnostics.cancel\"",
        "WS-7D (a polish mount with the app's commands)",
    ),
    // Checks `main` turned on with component tags (WS-9D/#49), which
    // measure what this app cannot change:
    // - a row whose control has a trailing value (Cache size's slider and
    //   "2 GB", Sync every's number and "minutes", the quiet-hours times,
    //   the accent swatches) is measured by its first native control, not
    //   by the field's control slot, so its trailing inset differs;
    (
        "*",
        "form_columns_align",
        "the control inset from each row's trailing edge differ",
        "WS-7D (measure the control slot)",
    ),
    // - on Windows the Form puts each card's control at the trailing edge
    //   (the Settings app's cards), which the check reads as unaligned
    //   leading edges;
    (
        "windows",
        "form_columns_align",
        "the controls' leading edges differ",
        "WS-7D / WS-10B (Windows card alignment)",
    ),
    // - under the Windows and GNOME presets a number input's first
    //   baseline is 3-4pt above its row label's (not on macOS);
    (
        "windows",
        "baselines_align",
        "NumberInput",
        "WS-7D (preset metrics) / WS-10B",
    ),
    (
        "gnome",
        "baselines_align",
        "NumberInput",
        "WS-7D (preset metrics) / WS-10B",
    ),
    // - the gap from the Accounts list to the Selected account header
    //   spans the Add Account button, which carries no polish tag;
    (
        "*",
        "spacing_on_scale",
        "\"Selected account\"",
        "WS-7D (untagged buttons between sections)",
    ),
    // - the banner's Sign In sits after the growing text column and
    //   before Dismiss, so neither of its insets in the banner is a scale
    //   value (the trailing one is Dismiss plus a gap plus the padding).
    (
        "*",
        "spacing_on_scale",
        "\"Sign In\"",
        "WS-7D / WS-10A (banner actions)",
    ),
];

/// Known findings that #42 (WS-7D) removes: until it is on main they may
/// or may not occur, so they are not reported as stale. Delete them, and
/// this list, in the merge of main after #42.
const GONE_WITH_42: &[&str] = &["\"Selected account\"", "\"Sign In\""];

fn known(preset: Preset, message: &str) -> Option<usize> {
    KNOWN.iter().position(|(p, assertion, text, _)| {
        (*p == "*" || *p == preset.name())
            && message.contains(&format!("{assertion}:"))
            && message.contains(text)
    })
}

/// The size the current pane gets in the assembled window (the sidebar,
/// the toolbar and the commands included) under `preset` at window size
/// `size`: the frame of its page, the trailing scroll view.
fn pane_size(preset: Preset, size: (f32, f32)) -> (f32, f32) {
    let p = Prefs::new();
    let app = settings::app_sized(p, size).theme(preset.theme());
    let mut ui = HeadlessUi::with_metrics(app, polish::PresetMetrics::new(preset));
    ui.flush();
    let page = ui
        .widgets
        .iter()
        .filter(|(id, w)| w.kind == aluminium::WidgetKind::Scroll && !ui.is_hidden(**id))
        .map(|(id, _)| ui.absolute_frame(*id))
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .expect("the page's scroll view");
    (page.width, page.height)
}

/// Every pane, at the size it gets in the assembled window at the minimum
/// and at the default window size, under every preset. (The polish model
/// does not look inside split panes, so the panes are checked at the size
/// the window gives them, measured from the running app by [`pane_size`];
/// it has no app commands, so command buttons show their ids here.
/// `every_control_of_the_assembled_window_fits_at_minimum_and_default_sizes`
/// runs the whole app.)
#[test]
fn every_pane_passes_polish_under_every_preset() {
    let mut failures = Vec::new();
    let mut matched = vec![false; KNOWN.len()];
    for preset in Preset::ALL {
        for window in [MIN, SIZE] {
            let size = pane_size(preset, window);
            for pane in Pane::ALL {
                let p = Prefs::new();
                for v in polish::check_scene(preset, size, move || settings::pane_view(p, pane)) {
                    let message = v.to_string();
                    match known(preset, &message) {
                        Some(i) => matched[i] = true,
                        None => failures.push(format!(
                            "{preset} window {}x{} (pane {}x{}) {pane:?}: {message}",
                            window.0, window.1, size.0, size.1
                        )),
                    }
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let stale: Vec<_> = KNOWN
        .iter()
        .zip(matched)
        .filter(|(k, m)| !m && !GONE_WITH_42.contains(&k.2))
        .map(|(k, _)| k)
        .collect();
    assert!(
        stale.is_empty(),
        "known findings that no longer occur: {stale:?}"
    );
}

/// One grouped section as laid out: its row frames' tops and bottoms.
struct Section {
    /// Each row's (top, bottom), in order.
    rows: Vec<(f32, f32)>,
    /// How many surfaces paint the rows (one per row for cards).
    surfaces: usize,
}

/// The grouped sections of a form pane under `preset`, from the frames:
/// a section is a run of wide painted surfaces at the page's leading edge
/// no more than the preset's `row_gap` apart; inside one surface, rows are
/// separated by dividers.
fn sections(layout: &polish::Layout, row_gap: f32) -> (Vec<Section>, Vec<(f32, f32)>) {
    use aluminium::{NativeParent, WidgetKind};
    let page = layout.nodes[0].id;
    let on_page: Vec<&polish::Node> = layout
        .nodes
        .iter()
        .filter(|n| n.parent == NativeParent::ScrollContent(page) && n.frame.height > 0.0)
        .collect();
    let leading = on_page
        .iter()
        .filter(|n| n.kind == WidgetKind::Surface)
        .map(|n| n.frame.x)
        .fold(f32::MAX, f32::min);
    let mut groups: Vec<&polish::Node> = on_page
        .iter()
        .copied()
        .filter(|n| n.kind == WidgetKind::Surface && n.background.is_some() && n.frame.x == leading)
        .collect();
    groups.sort_by(|a, b| a.frame.y.total_cmp(&b.frame.y));
    let dividers: Vec<f32> = on_page
        .iter()
        .filter(|n| n.kind == WidgetKind::Divider)
        .map(|n| n.frame.y)
        .collect();
    let mut out: Vec<Section> = Vec::new();
    let mut last_bottom = f32::MIN;
    for g in groups {
        let (top, bottom) = (g.frame.y, g.frame.y + g.frame.height);
        let mut edges = vec![top];
        edges.extend(dividers.iter().copied().filter(|&y| y > top && y < bottom));
        edges.push(bottom);
        let rows: Vec<(f32, f32)> = edges.windows(2).map(|w| (w[0], w[1])).collect();
        match out.last_mut() {
            Some(section) if top - last_bottom <= row_gap + polish::EPSILON => {
                section.rows.extend(rows);
                section.surfaces += 1;
            }
            _ => out.push(Section { rows, surfaces: 1 }),
        }
        last_bottom = bottom;
    }
    // Text at the leading edge: section headers and footers.
    let labels: Vec<(f32, f32)> = on_page
        .iter()
        .filter(|n| n.kind == WidgetKind::Label && n.frame.x == leading)
        .map(|n| (n.frame.y, n.frame.y + n.frame.height))
        .collect();
    (out, labels)
}

#[test]
fn grouped_rows_follow_the_preset_row_metrics() {
    for preset in Preset::ALL {
        let metrics = preset.theme().layout;
        let group_gap = metrics.get(aluminium::Space::Group).expect("Space::Group");
        for pane in [Pane::General, Pane::Notifications, Pane::Advanced] {
            let p = Prefs::new();
            let layout = polish::mount(preset, SIZE, move || settings::pane_view(p, pane));
            let (sections, labels) = sections(&layout, metrics.row_gap);
            assert!(
                sections.len() >= 2,
                "{preset} {pane:?}: grouped sections found"
            );
            for (i, section) in sections.iter().enumerate() {
                for &(top, bottom) in &section.rows {
                    assert!(
                        bottom - top + polish::EPSILON >= metrics.form_row_min_height,
                        "{preset} {pane:?} section {i}: a {}pt row, under form_row_min_height {}",
                        bottom - top,
                        metrics.form_row_min_height
                    );
                }
                if metrics.row_gap > 0.0 {
                    // Windows: each row is its own card, `row_gap` apart.
                    assert_eq!(
                        section.surfaces,
                        section.rows.len(),
                        "{preset} {pane:?} section {i}: one card per row"
                    );
                    for pair in section.rows.windows(2) {
                        let gap = pair[1].0 - pair[0].1;
                        assert!(
                            (gap - metrics.row_gap).abs() < polish::EPSILON,
                            "{preset} {pane:?} section {i}: cards {gap}pt apart, not row_gap {}",
                            metrics.row_gap
                        );
                    }
                } else {
                    // macOS and GNOME: the rows share one surface.
                    assert_eq!(
                        section.surfaces, 1,
                        "{preset} {pane:?} section {i}: one shared surface"
                    );
                }
            }
            // Between sections: the end of one (its last row, or its
            // footer) to the start of the next (its header, or its first
            // row) is `Space::Group`.
            for (i, pair) in sections.windows(2).enumerate() {
                let end = pair[0].rows.last().unwrap().1;
                let next = pair[1].rows[0].0;
                let between: Vec<&(f32, f32)> = labels
                    .iter()
                    .filter(|(t, b)| *t >= end && *b <= next)
                    .collect();
                let end = between
                    .iter()
                    .filter(|(t, _)| *t - end < group_gap)
                    .map(|l| l.1)
                    .fold(end, f32::max);
                let start = between
                    .iter()
                    .filter(|(t, _)| *t > end)
                    .map(|l| l.0)
                    .fold(next, f32::min);
                assert!(
                    (start - end - group_gap).abs() < polish::EPSILON,
                    "{preset} {pane:?}: sections {i} and {} are {}pt apart, not Space::Group {group_gap}",
                    i + 1,
                    start - end
                );
            }
        }
    }
}

/// The window's minimum size (`WAVE4B.md` §3.4).
const MIN: (f32, f32) = (420.0, 480.0);

/// Every visible control of the assembled window (sidebar, toolbar,
/// commands and the pane) under `preset` at `size`, on `pane`, whose frame
/// leaves the window's content horizontally: `(kind, text, left, right)`.
fn outside_the_window(
    preset: Preset,
    size: (f32, f32),
    pane: Pane,
) -> Vec<(aluminium::WidgetKind, String, f32, f32)> {
    let p = Prefs::new();
    p.pane.set(Some(pane));
    let app = settings::app_sized(p, size).theme(preset.theme());
    let mut ui = HeadlessUi::with_metrics(app, polish::PresetMetrics::new(preset));
    ui.flush();
    let window = ui.widgets.keys().next().map(|id| ui.window_of(*id));
    assert!(window.is_some(), "{preset} {pane:?}: a window with widgets");
    let mut out: Vec<_> = ui
        .widgets
        .iter()
        .filter(|(id, w)| w.has_frame && w.frame.width > 0.0 && !ui.is_hidden(**id))
        .filter_map(|(id, w)| {
            let f = ui.absolute_frame(*id);
            let (left, right) = (f.x, f.x + f.width);
            (left < -polish::EPSILON || right > size.0 + polish::EPSILON)
                .then(|| (w.kind, w.text.clone(), left, right))
        })
        .collect();
    out.sort_by(|a, b| a.2.total_cmp(&b.2));
    out
}

/// At the minimum and the default size, under every preset, on every
/// pane, no control lies outside the window (the banner's actions and the
/// export's Cancel wrap under their text when the row is narrow).
#[test]
fn every_control_of_the_assembled_window_fits_at_minimum_and_default_sizes() {
    let mut failures = Vec::new();
    for preset in Preset::ALL {
        // The minimum, the platforms' 600-point compact width, either side
        // of the width where this app's sidebar expands, and the default.
        let expand = settings::SIDEBAR_EXPANDS_AT;
        for size in [
            MIN,
            (600.0, MIN.1),
            (601.0, MIN.1),
            (expand - 1.0, MIN.1),
            (expand, MIN.1),
            SIZE,
        ] {
            for pane in Pane::ALL {
                for (kind, text, left, right) in outside_the_window(preset, size, pane) {
                    failures.push(format!(
                        "{preset} {}x{} {pane:?}: {kind:?} {text:?} spans x={left}..{right}",
                        size.0, size.1
                    ));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
