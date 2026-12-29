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
    // - on Windows the Form puts each card's control at the trailing edge
    //   (the Settings app's cards), which the check reads as unaligned
    //   leading edges (General's Select, switches and radio group);
    (
        "windows",
        "form_columns_align",
        "the controls' leading edges differ",
        "WS-7D follow-up (Windows cards)",
    ),
    // The hour and the minute of a time picker are parts of one field, as
    // high as it is less its border, and as wide as two digits: the field is
    // the target, and a part is chosen by keyboard or by a press on it. The
    // library draws them; macOS has AppKit's own control.
    (
        "windows",
        "hit_targets",
        "is 20x28, below the minimum hit target 32",
        "W6-K1 (the drawn time field's parts)",
    ),
    (
        "gnome",
        "hit_targets",
        "is 22x30, below the minimum hit target 34",
        "W6-K1 (the drawn time field's parts)",
    ),
];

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
        .filter(|(_, m)| !m)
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
        .filter(|n| n.kind == WidgetKind::Label && n.alignment_rect().x == leading)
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

/// The assembled window under `preset` at its default size, on `pane`.
fn window(preset: Preset, p: Prefs, pane: Pane) -> HeadlessUi {
    p.pane.set(Some(pane));
    let app = settings::app_sized(p, SIZE).theme(preset.theme());
    let mut ui = HeadlessUi::with_metrics(app, polish::PresetMetrics::new(preset));
    ui.flush();
    ui
}

/// The frames of the visible widgets of `kind` that `picks` picks.
fn frames(
    ui: &HeadlessUi,
    kind: aluminium::WidgetKind,
    picks: impl Fn(&aluminium::headless::FakeWidget) -> bool,
) -> Vec<aluminium::Rect> {
    ui.widgets
        .iter()
        .filter(|(id, w)| w.kind == kind && !ui.is_hidden(**id) && picks(w))
        .map(|(id, _)| ui.absolute_frame(*id))
        .collect()
}

/// POL-G3: the number input is as wide as the control asks to be, not as
/// the app says, nor wider. (The library's default for one is 200 points,
/// whatever its range.)
#[test]
fn a_number_input_has_its_own_width() {
    use aluminium::{App, NumberInput, Row, WidgetKind, Window};
    for preset in Preset::ALL {
        let alone = App::new()
            .window(Window::new("Alone", || {
                Row::new()
                    .align(aluminium::Align::Start)
                    .child(NumberInput::new(1.0, 120.0))
                    .into()
            }))
            .theme(preset.theme());
        let mut alone = HeadlessUi::with_metrics(alone, polish::PresetMetrics::new(preset));
        alone.flush();
        let own = frames(&alone, WidgetKind::NumberInput, |_| true)[0].width;
        let ui = window(preset, Prefs::new(), Pane::Accounts);
        let shown = frames(&ui, WidgetKind::NumberInput, |_| true);
        assert_eq!(shown.len(), 1, "{preset}: Sync every");
        assert_eq!(shown[0].width, own, "{preset}");
    }
}

/// POL-W16: a time is as wide as its picker needs, not as a text field, and
/// ends where the switches over it do.
#[test]
fn a_time_picker_is_no_wider_than_it_needs() {
    use aluminium::prelude::{Time, TimePicker};
    use aluminium::{signal, App, Row, WidgetKind, Window};
    for preset in Preset::ALL {
        let alone = App::new()
            .window(Window::new("Alone", || {
                Row::new()
                    .align(aluminium::Align::Start)
                    .child(TimePicker::new(signal(Time::default())).test_id("alone"))
                    .into()
            }))
            .theme(preset.theme());
        let mut alone = HeadlessUi::with_metrics(alone, polish::PresetMetrics::new(preset));
        alone.flush();
        let frame = |ui: &HeadlessUi, id: &str| {
            ui.absolute_frame(ui.find_by_test_id(id).unwrap_or_else(|| panic!("{id}")))
        };
        let own = frame(&alone, "alone").width;
        let ui = window(preset, Prefs::new(), Pane::Notifications);
        let end = |f: aluminium::Rect| f.x + f.width;
        let switches = frames(&ui, WidgetKind::Switch, |_| true);
        for id in ["notifications.from", "notifications.to"] {
            let shown = frame(&ui, id);
            assert_eq!(shown.width, own, "{preset}: {id}");
            assert_eq!(end(shown), end(switches[0]), "{preset}: {id} ends");
        }
    }
}

/// POL-G9: the accounts lie on the group's surface: the list, inside it,
/// paints none of its own.
#[test]
fn the_accounts_are_on_the_groups_surface() {
    for preset in Preset::ALL {
        let ui = window(preset, Prefs::new(), Pane::Accounts);
        let (id, list) = ui
            .widgets
            .iter()
            .find(|(id, w)| {
                w.a11y_role == Some(aluminium::AccessibilityRole::List)
                    && w.a11y_label.as_deref() == Some("Accounts")
                    && !ui.is_hidden(**id)
            })
            .expect("the list");
        let clear = |c: Option<aluminium::Rgba>| c.is_none_or(|c| c.a == 0);
        assert!(clear(list.background), "{preset}: {:?}", list.background);
        let f = ui.absolute_frame(*id);
        let group = ui.widgets.iter().find(|(id, w)| {
            let g = ui.absolute_frame(**id);
            w.kind == aluminium::WidgetKind::Surface
                && !clear(w.background)
                && g.x < f.x
                && g.y < f.y
                && g.x + g.width > f.x + f.width
                && g.y + g.height > f.y + f.height
        });
        assert!(group.is_some(), "{preset}: a painted group round the list");
    }
}

/// POL-G11: without its banner the pane starts where the banner did: its
/// slot goes with it, and the gap under it.
#[test]
fn a_dismissed_banner_leaves_no_gap() {
    use aluminium::WidgetKind;
    let first = |ui: &HeadlessUi, title: &str| {
        frames(ui, WidgetKind::Label, |w| w.text == title)
            .into_iter()
            // The window's sidebar has an Accounts too.
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap_or_else(|| panic!("{title} is shown"))
    };
    for preset in Preset::ALL {
        let p = Prefs::new();
        let mut ui = window(preset, p, Pane::Accounts);
        let banner = frames(&ui, WidgetKind::Surface, |w| {
            w.a11y_label.as_deref() == Some("Sign-in needed")
        })[0];
        assert!(first(&ui, "Selected account").y > banner.y);
        let heading = |ui: &HeadlessUi| {
            // The group's title: the topmost "Accounts" over the list.
            let list = frames(ui, WidgetKind::Surface, |w| {
                w.a11y_role == Some(aluminium::AccessibilityRole::List)
                    && w.a11y_label.as_deref() == Some("Accounts")
            })[0];
            frames(ui, WidgetKind::Label, |w| w.text == "Accounts")
                .into_iter()
                .filter(|f| f.x > SIDEBAR_END && f.y < list.y)
                .max_by(|a, b| a.y.total_cmp(&b.y))
                .expect("the group's title")
        };
        assert!(heading(&ui).y > banner.y + banner.height);
        p.banner_dismissed.set(true);
        ui.flush();
        assert_eq!(heading(&ui).y, banner.y, "{preset}: dismissed");
        // Signed in: no banner either.
        p.banner_dismissed.set(false);
        ui.flush();
        assert!(heading(&ui).y > banner.y, "{preset}: back");
        for account in p.accounts.get() {
            account.needs_sign_in.set(false);
        }
        ui.flush();
        assert_eq!(heading(&ui).y, banner.y, "{preset}: signed in");
    }
}

/// Somewhere in the window's sidebar: what is further is in the pane.
const SIDEBAR_END: f32 = 150.0;
