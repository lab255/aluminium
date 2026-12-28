//! The kit playground's acceptance (`WAVE4B.md` §3.5), headless:
//!
//! * every public field of `DesignKit` has a control (`kit.<key>`);
//! * moving any control patches widgets (`SetProp`, `SetFrame` where a
//!   metric changes) and creates or destroys none;
//! * choosing a preset sets every control to that preset's values, and
//!   Copy TOML puts on the clipboard a TOML that loads back to the same
//!   kit;
//! * the status bar's issue count is `validate()`'s, and the Contrast
//!   tab's failing cells are `Theme::contrast_issues`;
//! * under each built-in kit the kit column passes `polish` (contrast,
//!   hit targets, spacing on the scale);
//! * the swatch grid's columns are equal and no card is clipped at the
//!   minimum window size.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod playground;

use aluminium::headless::HeadlessUi;
use aluminium::theme::{Accent, DesignKit, Easing, KitWarning, Platform};
use aluminium::{Event, Key, Modifiers, Mutation, Rgba, WidgetId, WidgetKind, WindowId};
use aluminium_testkit::polish::{Preset, PresetMetrics};
use playground::{contrast_table, Param, CONDITIONS, CUSTOM, PRESETS, SECTIONS};

const WINDOW: WindowId = WindowId(1);

/// Click the preview tab titled `title`: the tab strip's segment is the
/// clickable surface around its title.
fn open_tab(ui: &mut HeadlessUi, title: &str) {
    let label = ui
        .find_by_text(title)
        .unwrap_or_else(|| panic!("no {title} tab"));
    let aluminium::NativeParent::SurfaceContent(segment) = ui.widget(label).parent else {
        panic!("the {title} title has no parent widget");
    };
    ui.click_id(segment);
}

fn id(ui: &HeadlessUi, test_id: &str) -> WidgetId {
    ui.find_by_test_id(test_id)
        .unwrap_or_else(|| panic!("no widget with test id {test_id:?}"))
}

fn params() -> impl Iterator<Item = &'static Param> {
    SECTIONS.iter().flat_map(|(_, params)| params.iter())
}

/// Every leaf key of `kit` serialised as TOML, dotted (`radius.base`).
fn toml_keys(kit: &DesignKit) -> Vec<String> {
    fn walk(prefix: &str, table: &toml::Table, out: &mut Vec<String>) {
        for (key, value) in table {
            let path = if prefix.is_empty() {
                key.clone()
            } else {
                format!("{prefix}.{key}")
            };
            match value {
                toml::Value::Table(t) => walk(&path, t, out),
                _ => out.push(path),
            }
        }
    }
    let table: toml::Table = toml::from_str(&kit.to_toml().unwrap()).unwrap();
    let mut out = Vec::new();
    walk("", &table, &mut out);
    out
}

/// A kit with every optional field set, so every key is serialised.
fn full_kit() -> DesignKit {
    let mut kit = DesignKit::aluminium();
    let some = Some(Rgba::rgb(0x12, 0x34, 0x56));
    kit.status.danger = some;
    kit.status.warning = some;
    kit.status.success = some;
    kit.status.info = some;
    kit.focus_ring.color = some;
    // A unit variant, so `motion.easing` is one key rather than a table.
    kit.motion.easing = Easing::EaseOut;
    kit
}

#[test]
fn every_kit_field_has_a_control() {
    let keys = toml_keys(&full_kit());
    assert!(keys.len() >= 25, "only {} keys: {keys:?}", keys.len());
    let ui = HeadlessUi::new(playground::app());
    let missing: Vec<&String> = keys
        .iter()
        .filter(|key| ui.find_by_test_id(&format!("kit.{key}")).is_none())
        .collect();
    assert!(
        missing.is_empty(),
        "keys with no kit.<key> control: {missing:?}"
    );
    // And the form's table names exactly those keys (plus the name, which
    // heads the form).
    let mut table: Vec<&str> = params().map(|p| p.key()).chain(["name"]).collect();
    let mut keys: Vec<&str> = keys.iter().map(String::as_str).collect();
    table.sort_unstable();
    keys.sort_unstable();
    assert_eq!(table, keys);
}

/// Deliver `event` and return its batch, applied.
fn deliver(ui: &mut HeadlessUi, event: Event) -> Vec<Mutation> {
    let batch = ui.core().handle_event(event);
    ui.apply_mutations(batch.clone());
    batch
}

/// The event that moves `control` to a different value.
fn nudge(ui: &HeadlessUi, control: WidgetId, key: &str) -> Event {
    let w = ui.widget(control);
    match w.kind {
        WidgetKind::Slider => {
            let value = if (w.value - w.min).abs() > (w.max - w.value).abs() {
                w.min
            } else {
                w.max
            };
            Event::ValueChanged { id: control, value }
        }
        // Contrast mode to High: System and Standard look the same while
        // the platform asks for standard contrast.
        WidgetKind::Select if key == "kit.contrast" => Event::SelectionChanged {
            id: control,
            index: 2,
        },
        WidgetKind::Select => Event::SelectionChanged {
            id: control,
            index: (w.selected + 1) % w.items.len().saturating_sub(1).max(1),
        },
        WidgetKind::Switch => Event::Toggled {
            id: control,
            value: !w.checked,
        },
        WidgetKind::TextInput => Event::TextChanged {
            id: control,
            text: match key {
                "kit.name" => "Test kit".into(),
                "kit.accent" => "#D6336C".into(),
                _ => "#2B8A3E".into(),
            },
        },
        // A themed segmented control: step with the keyboard.
        WidgetKind::Surface => Event::KeyDown {
            id: control,
            key: if w.selected == 0 { Key::End } else { Key::Home },
            modifiers: Modifiers::NONE,
        },
        other => panic!("{key}: unexpected control kind {other:?}"),
    }
}

#[test]
fn moving_any_control_patches_and_never_rebuilds() {
    let mut ui = HeadlessUi::new(playground::app());
    let mut keys: Vec<String> = params().map(|p| format!("kit.{}", p.key())).collect();
    keys.push("kit.name".into());
    let mut failures = Vec::new();
    for key in &keys {
        let control = id(&ui, key);
        let event = nudge(&ui, control, key);
        let batch = deliver(&mut ui, event);
        let rebuilt: Vec<&Mutation> = batch
            .iter()
            .filter(|m| matches!(m, Mutation::Create { .. } | Mutation::Destroy { .. }))
            .collect();
        if !rebuilt.is_empty() {
            failures.push(format!(
                "{key}: {} creates or destroys: {rebuilt:?}",
                rebuilt.len()
            ));
        }
        // Parameters nothing in the window shows: the name (only its own
        // field, which already has the text), the easing (no animation is
        // running), fitting the hit target (Aluminium's controls are
        // already above this platform's minimum), the focus ring's style
        // (no control in the kit column has focus) and the elevation (no
        // core component draws the theme's `Elevations` yet; reported to
        // the coordinator from #53 round 1).
        let invisible = [
            "kit.name",
            "kit.motion.easing",
            "kit.fit_hit_target",
            "kit.focus_ring.style",
            "kit.elevation",
        ];
        if !invisible.contains(&key.as_str())
            && !batch.iter().any(|m| matches!(m, Mutation::SetProp { .. }))
        {
            failures.push(format!("{key}: no SetProp"));
        }
        // Metrics that size controls move frames in the kit column.
        if ["kit.control_height", "kit.type_scale.base", "kit.density"].contains(&key.as_str())
            && !batch.iter().any(|m| matches!(m, Mutation::SetFrame { .. }))
        {
            failures.push(format!("{key}: no SetFrame"));
        }
    }
    // Every change made the kit Custom.
    assert_eq!(ui.widget(id(&ui, "kit.preset")).selected, CUSTOM);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Whether the control for `param` shows `kit`'s value.
fn shows(ui: &HeadlessUi, param: &Param, kit: &DesignKit) -> Result<(), String> {
    let w = ui.widget(id(ui, &format!("kit.{}", param.key())));
    let (shown, want) = match param {
        Param::Slider(p) => {
            // The slider clamps to its range, as the kit's builder does.
            let want = (p.get)(kit).clamp(p.min, p.max);
            ((w.value - want).abs() < 1e-6, format!("{want}"))
        }
        Param::Choice(p) => (w.selected == (p.get)(kit), format!("{}", (p.get)(kit))),
        Param::Switch(p) => (w.checked == (p.get)(kit), format!("{}", (p.get)(kit))),
        Param::Color(p) => (w.text == (p.get)(kit), (p.get)(kit)),
    };
    if shown {
        Ok(())
    } else {
        Err(format!("{} shows {w:?}, want {want}", param.key()))
    }
}

#[test]
fn a_preset_sets_every_control_and_copy_toml_loads_back() {
    let mut ui = HeadlessUi::new(playground::app());
    let preset = id(&ui, "kit.preset");
    let mut failures = Vec::new();
    // Graphite, Sorbet, Paper, Fluent, then Aluminium: every control
    // changes at least once on the way.
    for index in [1, 2, 3, 4, 0] {
        ui.select(preset, index);
        let kit = playground::preset_kit(index);
        for param in params() {
            if let Err(e) = shows(&ui, param, &kit) {
                failures.push(format!("{}: {e}", PRESETS[index]));
            }
        }
        if ui.widget(id(&ui, "kit.name")).text != kit.name {
            failures.push(format!("{}: name not shown", PRESETS[index]));
        }
        // Copy TOML, from the Kit menu: the clipboard holds this kit.
        ui.choose_menu_item(&["Kit", "Copy TOML"]).unwrap();
        let toml = ui
            .chrome
            .clipboard
            .clone()
            .expect("Copy TOML wrote the clipboard");
        let loaded = DesignKit::from_toml(&toml).expect("the copied TOML loads");
        if loaded != kit {
            failures.push(format!(
                "{}: TOML round trip differs:\n{toml}",
                PRESETS[index]
            ));
        }
        assert!(
            ui.has_text("Kit copied as TOML"),
            "a toast confirms the copy"
        );
    }
    // A custom kit round-trips too, every optional field included.
    let kit = full_kit();
    assert_eq!(DesignKit::from_toml(&kit.to_toml().unwrap()).unwrap(), kit);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn reset_returns_to_the_preset_the_kit_started_from() {
    let mut ui = HeadlessUi::new(playground::app());
    ui.select(id(&ui, "kit.preset"), 2);
    let radius = id(&ui, "kit.radius.base");
    let batch = deliver(
        &mut ui,
        Event::ValueChanged {
            id: radius,
            value: 20.0,
        },
    );
    assert!(!batch.is_empty());
    assert_eq!(ui.widget(id(&ui, "kit.preset")).selected, CUSTOM);
    ui.choose_menu_item(&["Kit", "Reset"]).unwrap();
    assert_eq!(ui.widget(id(&ui, "kit.preset")).selected, 2);
    let sorbet = playground::preset_kit(2);
    for param in params() {
        shows(&ui, param, &sorbet).unwrap();
    }
}

/// The platform the app sees: its core's, which is not the compile
/// target's (`playground::platform()` called outside a core) on every host.
/// The headless core reports its own default platform.
fn app_platform(ui: &HeadlessUi) -> Platform {
    ui.core().metrics().platform()
}

/// The contrast-warning scene's kit: Aluminium on the system accent. A
/// seeded accent never fails, because the kit builder moves it along its
/// lightness until every pair passes; the system accent is checked as the
/// platform reports it, with white text on it, and fails on every
/// platform (white on #007AFF is 4.0:1).
fn weak_accent() -> DesignKit {
    DesignKit::aluminium().accent(Accent::System)
}

/// The app under each preset's metrics: the default headless core (macOS),
/// then each platform the polish model stands in for, so a check that mixes
/// the compile target's platform with the app's fails on every host.
fn on_every_platform(test: impl Fn(HeadlessUi)) {
    test(HeadlessUi::new(playground::app()));
    for preset in Preset::ALL {
        test(HeadlessUi::with_metrics(
            playground::app(),
            PresetMetrics::new(preset),
        ));
    }
}

#[test]
fn the_status_bar_counts_what_validate_finds() {
    on_every_platform(status_bar_counts);
}

fn status_bar_counts(mut ui: HeadlessUi) {
    let platform = app_platform(&ui);
    let preset = id(&ui, "kit.preset");
    let check = |ui: &HeadlessUi, kit: &DesignKit, what: &str| {
        let warnings = kit.validate_for(platform);
        let contrast = warnings
            .iter()
            .filter(|w| matches!(w, KitWarning::Contrast(i) if i.terminal.is_none()))
            .count();
        let terminal = warnings
            .iter()
            .filter(|w| matches!(w, KitWarning::Contrast(i) if i.terminal.is_some()))
            .count();
        let leading = ui.widget(id(ui, "status.contrast")).text.clone();
        let trailing = ui.widget(id(ui, "status.warnings")).text.clone();
        let (want_leading, want_trailing) = playground::status_text(&warnings);
        assert_eq!(
            (&leading, &trailing),
            (&want_leading, &want_trailing),
            "{what}"
        );
        let shown: usize = leading
            .split_whitespace()
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        assert_eq!(shown, contrast, "{what}: {leading:?}");
        let others = warnings.len() - contrast - terminal;
        let shown_others: usize = trailing
            .split_whitespace()
            .next()
            .and_then(|n| n.parse().ok())
            .unwrap_or(0);
        assert_eq!(shown_others, others, "{what}: {trailing:?}");
    };
    for (index, name) in PRESETS.iter().enumerate().take(CUSTOM) {
        ui.select(preset, index);
        check(&ui, &playground::preset_kit(index), name);
    }
    // The contrast-warning scene's kit: a pale accent.
    let accent = id(&ui, "kit.accent");
    ui.type_text(accent, "system");
    let weak = weak_accent();
    let shown = DesignKit::from_toml(&{
        ui.choose_menu_item(&["Kit", "Copy TOML"]).unwrap();
        ui.chrome.clipboard.clone().unwrap()
    })
    .unwrap();
    assert_eq!(shown.accent, weak.accent);
    assert!(
        !weak.validate_for(platform).is_empty(),
        "the weak accent must produce warnings"
    );
    check(&ui, &shown, "weak accent");
}

#[test]
fn the_status_bar_leaves_out_a_cell_grids_pairs() {
    // On Linux the weak accent fails the terminal's selection pairs as
    // well as the table's; the bar counts only what the contrast tab
    // shows.
    let mut failed_terminal = false;
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        let warnings = weak_accent().validate_for(platform);
        failed_terminal |= warnings
            .iter()
            .any(|w| matches!(w, KitWarning::Contrast(i) if i.terminal.is_some()));
        let table = warnings
            .iter()
            .filter(|w| matches!(w, KitWarning::Contrast(i) if i.terminal.is_none()))
            .count();
        let (leading, trailing) = playground::status_text(&warnings);
        let want = match table {
            0 => "✓ No contrast issues".to_string(),
            1 => "1 contrast issue".to_string(),
            n => format!("{n} contrast issues"),
        };
        assert_eq!(leading, want, "{platform:?}");
        assert!(!trailing.contains("other"), "{platform:?}: {trailing:?}");
    }
    assert!(failed_terminal, "the weak accent must fail a terminal pair");
}

/// The issues as (foreground, background, appearance, high contrast).
/// The cells of `CONTRAST_PAIRS` that `contrast_issues` fails; a cell
/// grid's pairs (`ContrastIssue::terminal`) are not in the table.
fn issue_cells(kit: &DesignKit, platform: Platform) -> Vec<String> {
    let mut out: Vec<String> = kit
        .build_for(platform)
        .contrast_issues(platform)
        .iter()
        .filter(|i| i.terminal.is_none())
        .map(|i| {
            format!(
                "{:?}/{:?} {:?} {}",
                i.foreground, i.background, i.appearance, i.high_contrast
            )
        })
        .collect();
    out.sort();
    out
}

#[test]
fn the_contrast_tab_fails_exactly_the_contrast_issues() {
    let pairs = aluminium::theme::kit::CONTRAST_PAIRS;
    let mut kits: Vec<DesignKit> = (0..CUSTOM).map(playground::preset_kit).collect();
    kits.push(weak_accent());
    for platform in [Platform::MacOS, Platform::Windows, Platform::Linux] {
        for kit in &kits {
            let theme = kit.build_for(platform);
            let table = contrast_table(&theme, platform);
            assert_eq!(table.len(), pairs.len());
            let mut failing = Vec::new();
            for (row, cells) in table.iter().enumerate() {
                let (fg, bg, _) = pairs[row];
                for (column, cell) in cells.iter().enumerate() {
                    let (appearance, high) = CONDITIONS[column];
                    // The measured ratio agrees with the pass mark.
                    assert_eq!(
                        cell.ratio + 1e-3 < cell.minimum,
                        cell.fails,
                        "{} {platform:?} {fg:?}/{bg:?} {appearance:?} {high}: {cell:?}",
                        kit.name
                    );
                    if cell.fails {
                        failing.push(format!("{fg:?}/{bg:?} {appearance:?} {high}"));
                    }
                }
            }
            failing.sort();
            assert_eq!(
                failing,
                issue_cells(kit, platform),
                "{} {platform:?}",
                kit.name
            );
            // And the ratios are the ones the check measured.
            for issue in theme
                .contrast_issues(platform)
                .into_iter()
                .filter(|i| i.terminal.is_none())
            {
                let row = pairs
                    .iter()
                    .position(|&(f, b, _)| f == issue.foreground && b == issue.background)
                    .unwrap();
                let column = CONDITIONS
                    .iter()
                    .position(|&c| c == (issue.appearance, issue.high_contrast))
                    .unwrap();
                let cell = table[row][column];
                assert!(
                    (cell.ratio - issue.ratio).abs() < 1e-6,
                    "{} {issue}: table says {}",
                    kit.name,
                    cell.ratio
                );
            }
        }
    }
    assert!(
        !issue_cells(&weak_accent(), Platform::MacOS).is_empty(),
        "the weak accent fails somewhere"
    );
}

/// A cell grid's pair names the tokens it stands for (here the list's
/// selection, which the grid's selection uses), but the table is
/// `CONTRAST_PAIRS`: an unreadable grid selection leaves the list's cell
/// passing.
#[test]
fn a_cell_grid_issue_does_not_fail_the_tables_pair() {
    use aluminium::theme::{Color, ColorToken, Theme};
    let platform = Platform::MacOS;
    let mut theme = Theme::for_platform(platform);
    // Near the selection's own blue: unreadable on it.
    theme.components.terminal.selected_text = Some(Color::Rgba(Rgba::rgb(0, 100, 230)));
    let grid_issue = theme.contrast_issues(platform).into_iter().any(|i| {
        i.terminal.is_some()
            && (i.foreground, i.background)
                == (ColorToken::SelectedLabel, ColorToken::SelectedBackground)
    });
    assert!(grid_issue, "the grid's selection fails");
    let row = aluminium::theme::kit::CONTRAST_PAIRS
        .iter()
        .position(|&(f, b, _)| {
            (f, b) == (ColorToken::SelectedLabel, ColorToken::SelectedBackground)
        })
        .unwrap();
    let table = contrast_table(&theme, platform);
    assert!(
        table[row].iter().all(|cell| !cell.fails),
        "{:?}",
        table[row]
    );
}

#[test]
fn the_contrast_tab_shows_the_failing_cells() {
    on_every_platform(contrast_tab_fails);
}

fn contrast_tab_fails(mut ui: HeadlessUi) {
    ui.type_text(id(&ui, "kit.accent"), "system");
    let platform = app_platform(&ui);
    let want = weak_accent()
        .build_for(platform)
        .contrast_issues(platform)
        .iter()
        .filter(|i| i.terminal.is_none())
        .count();
    let pairs = aluminium::theme::kit::CONTRAST_PAIRS.len();
    let failing = (0..pairs)
        .flat_map(|row| (0..CONDITIONS.len()).map(move |column| (row, column)))
        .filter(|(row, column)| {
            ui.widget(id(&ui, &format!("contrast.{row}.{column}")))
                .text
                .ends_with('✗')
        })
        .count();
    assert_eq!(failing, want, "{platform:?}");
}

/// The longest pair's name takes some 232 points in Windows' own font, which
/// the reference font here cannot tell, and the native column there is 14
/// points narrower than this one: 260 leaves the name whole.
#[test]
fn the_contrast_tab_leaves_the_names_room() {
    on_every_platform(|mut ui| {
        ui.choose_menu_item(&["View", "Contrast"]).unwrap();
        let name = ui
            .find_by_text("SecondaryLabel / WindowBackground")
            .expect("the longest name");
        let width = ui.widget(name).frame.width;
        assert!(width >= 260.0, "{:?}: {width}", app_platform(&ui));
    });
}

/// A polish violation in the kit column, by the sample controls it names.
struct Seen {
    kit: String,
    preset: aluminium_testkit::polish::Preset,
    assertion: &'static str,
    /// A vertical gap (`spacing_on_scale`).
    vertical: bool,
    /// Each widget's test id (its own or its nearest tagged ancestor's,
    /// without the `themed.` prefix), else its title.
    controls: Vec<String>,
}

impl Seen {
    fn only(&self, controls: &[&str]) -> bool {
        self.controls.iter().all(|c| controls.contains(&c.as_str()))
    }
}

/// A violation another workstream owns. Every entry must still match one,
/// so the fix fails this test until its entry is removed.
struct Known {
    owner: &'static str,
    what: &'static str,
    matches: fn(&Seen) -> bool,
}

const KNOWN: &[Known] = &[
    Known {
        owner: "WS-2",
        what: "themed checkbox, radio, switch and segments draw below the Windows \
               and GNOME minimum hit target (and Graphite's below macOS's), even \
               when the kit fits hit targets",
        matches: |s| s.assertion == "hit_targets" && s.only(&["check", "radio", "sync", "segment"]),
    },
    Known {
        owner: "WS-9D",
        what: "Graphite and Paper (and Fluent on GNOME) leave fit_hit_target off, \
               so their controls stay below the platform's minimum",
        matches: |s| {
            s.assertion == "hit_targets"
                && (s.kit == "Graphite"
                    || s.kit == "Paper"
                    || (s.kit == "Fluent" && s.preset == aluminium_testkit::polish::Preset::Gnome))
        },
    },
    Known {
        owner: "WS-2",
        what: "the themed search field is taller than a button of the same size \
               (32 against 30 on macOS, 44 against 39 under Sorbet) and its test id \
               is on the inner text input, so the gaps above and below the search \
               and buttons row are measured to the centred buttons, a point or two \
               off the Space::Group the row is placed at",
        matches: |s| {
            s.assertion == "spacing_on_scale"
                && s.vertical
                && s.controls.iter().any(|c| c == "cancel")
                && s.only(&[
                    "form.group",
                    "form.card",
                    "form.label",
                    "size",
                    "sync",
                    "cancel",
                    "save",
                    "check",
                    "radio",
                    "level",
                ])
        },
    },
];

#[test]
fn every_built_in_kit_passes_polish_in_the_kit_column() {
    use aluminium::NativeParent;
    use aluminium_testkit::polish::{
        contrast_in_layout, hit_targets, mount_with, spacing_on_scale, Layout, MountOptions, Node,
        Preset,
    };
    fn name(layout: &Layout, node: &Node) -> String {
        let mut at = Some(node);
        while let Some(n) = at {
            if let Some(tag) = n.tags.first() {
                return tag.name.trim_start_matches("themed.").to_string();
            }
            at = match n.parent {
                NativeParent::SurfaceContent(id) => layout.nodes.iter().find(|p| p.id == id),
                _ => None,
            };
        }
        let titles: Vec<_> = layout
            .nodes
            .iter()
            .filter(|c| c.parent == NativeParent::SurfaceContent(node.id) && !c.text.is_empty())
            .map(|c| c.text.clone())
            .collect();
        titles.join(" ")
    }
    let mut unknown = Vec::new();
    let mut matched = vec![0; KNOWN.len()];
    for index in 0..CUSTOM {
        let kit = playground::preset_kit(index);
        for preset in Preset::ALL {
            let theme = kit.build_for(preset.idiom().platform);
            let layout = mount_with(
                // The kit column's width at the default window size.
                MountOptions::new(preset, (360.0, 560.0)).theme(theme),
                playground::sample_column,
            );
            for v in contrast_in_layout(&layout)
                .into_iter()
                .chain(hit_targets(&layout))
                .chain(spacing_on_scale(&layout))
            {
                let seen = Seen {
                    kit: kit.name.clone(),
                    preset,
                    assertion: v.assertion,
                    vertical: v.message.starts_with("vertical gap"),
                    controls: layout
                        .nodes
                        .iter()
                        .filter(|n| v.message.contains(&layout.describe(n)))
                        .map(|n| name(&layout, n))
                        .collect(),
                };
                match KNOWN.iter().position(|k| (k.matches)(&seen)) {
                    Some(k) => matched[k] += 1,
                    None => unknown.push(format!("{} {preset}: {v} {:?}", kit.name, seen.controls)),
                }
            }
        }
    }
    assert!(
        unknown.is_empty(),
        "{} violations:\n{}",
        unknown.len(),
        unknown.join("\n")
    );
    for (known, count) in KNOWN.iter().zip(matched) {
        assert!(
            count > 0,
            "fixed, so remove its entry: {} ({})",
            known.what,
            known.owner
        );
    }
}

#[test]
fn the_swatch_grid_has_equal_columns_and_no_clipped_card_at_minimum_size() {
    let mut ui = HeadlessUi::new(playground::app());
    let spec = &playground::app().windows[0];
    ui.resize(WINDOW, spec.min_width, spec.min_height);
    open_tab(&mut ui, "Tokens");
    let tokens = aluminium::ColorToken::ALL;
    let frames: Vec<_> = tokens
        .iter()
        .map(|t| {
            let id = id(&ui, &format!("swatch.{t:?}"));
            assert!(!ui.is_hidden(id), "{t:?} is hidden");
            ui.absolute_frame(id)
        })
        .collect();
    let width = frames[0].width;
    assert!(width > 0.0);
    // Fill columns are snapped to whole points, so widths may differ by one.
    for (t, f) in tokens.iter().zip(&frames) {
        assert!(
            (f.width - width).abs() <= 1.0,
            "{t:?} is {} wide, the first is {width}",
            f.width
        );
    }
    // As many columns as the pane fits, left to right, the same in every
    // row.
    let n = playground::swatch_columns(spec.min_width);
    let columns: Vec<f32> = frames.iter().take(n).map(|f| f.x).collect();
    for (i, f) in frames.iter().enumerate() {
        assert!(
            (f.x - columns[i % n]).abs() <= 1.0,
            "{:?} is off its column",
            tokens[i]
        );
    }
    // No card runs past the window's trailing edge.
    for (t, f) in tokens.iter().zip(&frames) {
        assert!(
            f.x + f.width <= spec.min_width + 0.5,
            "{t:?} is clipped: {f:?} in a {}pt window",
            spec.min_width
        );
    }
}

/// Regression: the Tokens and Type tabs were built before entering the
/// kit's scope, so their readouts described the window's theme.
#[test]
fn the_tokens_and_type_tabs_describe_the_kit() {
    use aluminium::theme::TextRole;
    use aluminium::{Appearance, ColorToken};
    let mut ui = HeadlessUi::new(playground::app());
    ui.select(id(&ui, "kit.preset"), 2);
    let theme = playground::preset_kit(2).build();
    open_tab(&mut ui, "Tokens");
    let accent = ui.widget(id(&ui, "swatch.Accent.value")).text.clone();
    assert_eq!(
        accent,
        playground::describe(theme.resolve(ColorToken::Accent, Appearance::Light))
    );
    open_tab(&mut ui, "Type");
    let s = theme.type_scale.get(TextRole::LargeTitle);
    assert_eq!(
        ui.widget(id(&ui, "type.LargeTitle")).text,
        format!("{:.0} / {:.0}  {}", s.size, s.line_height, s.weight.0)
    );
}

/// The colour field's error: a bad colour shows it and keeps the kit, a
/// blank field (mid-edit, and GTK's `set_text` passes through "") shows
/// none and keeps the kit, and a good colour clears it.
#[test]
fn a_colour_field_flags_bad_colours_but_not_a_blank_one() {
    let mut ui = HeadlessUi::new(playground::app());
    let accent = id(&ui, "kit.accent");
    let copied = |ui: &mut HeadlessUi| {
        ui.choose_menu_item(&["Kit", "Copy TOML"]).unwrap();
        DesignKit::from_toml(&ui.chrome.clipboard.clone().unwrap()).unwrap()
    };
    let error_shown = |ui: &HeadlessUi| {
        ui.widgets
            .iter()
            .filter(|(id, w)| w.text.contains("is not a colour") && !ui.is_hidden(**id))
            .count()
    };
    let before = copied(&mut ui);
    ui.type_text(accent, "#ZZZ");
    assert_eq!(error_shown(&ui), 1, "a bad colour is flagged");
    assert_eq!(copied(&mut ui), before, "a bad colour keeps the kit");
    ui.type_text(accent, "");
    assert_eq!(error_shown(&ui), 0, "a blank field is not flagged");
    assert_eq!(copied(&mut ui), before, "a blank field keeps the kit");
    ui.type_text(accent, "#ZZZ");
    ui.type_text(accent, "#D6336C");
    assert_eq!(error_shown(&ui), 0, "a good colour clears the error");
    assert_ne!(copied(&mut ui).accent, before.accent);
}

/// The View menu's item titled `title`.
fn view_item(ui: &HeadlessUi, title: &str) -> aluminium::NativeMenuItem {
    let menus = ui.menu_bar.clone().expect("a menu bar");
    let view = menus
        .iter()
        .find(|m| m.title == "View")
        .expect("a View menu");
    view.entries
        .iter()
        .find_map(|e| match e {
            aluminium::NativeMenuEntry::Item(i) if i.title == title => Some(i.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no View > {title}"))
}

/// The View menu opens each tab, with a primary-modifier digit, and checks
/// the open one; the strip and the menu share one selection.
#[test]
fn the_view_menu_opens_each_tab() {
    let mut ui = HeadlessUi::new(playground::app());
    for (tab, digit) in playground::PREVIEW_TABS
        .into_iter()
        .zip(['1', '2', '3', '4'])
        .rev()
    {
        ui.choose_menu_item(&["View", tab.title()]).unwrap();
        let open = ui
            .find_by_test_id(match tab {
                playground::PreviewTab::Preview => "native.sync",
                playground::PreviewTab::Tokens => "swatch.Accent.value",
                playground::PreviewTab::Type => "type.Body",
                playground::PreviewTab::Contrast => "contrast.0.0",
            })
            .is_some_and(|w| !ui.is_hidden(w));
        assert!(open, "View > {} opens its tab", tab.title());
        let item = view_item(&ui, tab.title());
        assert_eq!(item.checked, Some(true), "View > {}", tab.title());
        assert_eq!(
            item.shortcut.map(|s| s.key),
            Some(Key::Character(digit)),
            "View > {}",
            tab.title()
        );
    }
    // The strip and the menu share the selection.
    open_tab(&mut ui, "Tokens");
    assert_eq!(view_item(&ui, "Tokens").checked, Some(true));
    assert_eq!(view_item(&ui, "Preview").checked, Some(false));
}

/// The interactive widgets of `ui` that are visible but run past the
/// visible width of the scroll view they are in (or of the window): a
/// control cut off at the pane's edge. Each as "<description> at <frame>".
fn clipped_controls(ui: &HeadlessUi) -> Vec<String> {
    use aluminium::NativeParent;
    let window_width = ui.windows[&WINDOW].width;
    let mut out = Vec::new();
    for (&id, w) in &ui.widgets {
        if !w.is_interactive() || ui.is_hidden(id) {
            continue;
        }
        let frame = ui.absolute_frame(id);
        // The nearest scroll view's visible width, else the window's.
        let mut bounds = (0.0, window_width);
        let mut parent = w.parent;
        loop {
            match parent {
                NativeParent::ScrollContent(scroll) => {
                    let s = ui.absolute_frame(scroll);
                    bounds = (s.x, s.x + s.width);
                    break;
                }
                p => match p.container() {
                    Some(c) => parent = ui.widget(c).parent,
                    None => break,
                },
            }
        }
        if frame.x < bounds.0 - 0.5 || frame.x + frame.width > bounds.1 + 0.5 {
            out.push(format!(
                "{:?} {:?} {:?} at {frame:?}, visible {bounds:?}",
                w.kind,
                w.accessible_name(),
                w.text
            ));
        }
    }
    out.sort();
    out
}

/// The part of `id`'s frame its scroll views show (taken as scrolled to
/// the top), in window coordinates; empty when scrolled out of view.
fn visible_part(ui: &HeadlessUi, id: WidgetId) -> aluminium::Rect {
    use aluminium::NativeParent;
    let mut f = ui.absolute_frame(id);
    let mut parent = ui.widget(id).parent;
    while let Some(c) = parent.container() {
        if matches!(parent, NativeParent::ScrollContent(_)) {
            let s = ui.absolute_frame(c);
            let (x0, y0) = (f.x.max(s.x), f.y.max(s.y));
            let x1 = (f.x + f.width).min(s.x + s.width);
            let y1 = (f.y + f.height).min(s.y + s.height);
            f = aluminium::Rect {
                x: x0,
                y: y0,
                width: (x1 - x0).max(0.0),
                height: (y1 - y0).max(0.0),
            };
        }
        parent = ui.widget(c).parent;
    }
    f
}

/// What `id` draws of its visible part: inside its alignment insets (a
/// check box's indicator, a slider's trough), as rows space controls by
/// those edges, so neighbours' frames may overlap by their insets.
fn drawn_part(ui: &HeadlessUi, id: WidgetId) -> aluminium::Rect {
    let f = visible_part(ui, id);
    let insets = ui
        .core()
        .metrics()
        .control_metrics(ui.widget(id).kind, aluminium::ControlSize::Regular)
        .alignment_insets;
    aluminium::Rect {
        x: f.x + insets.left,
        y: f.y + insets.top,
        width: (f.width - insets.left - insets.right).max(0.0),
        height: (f.height - insets.top - insets.bottom).max(0.0),
    }
}

/// Visible leaf widgets of `ui` (labels and controls: widgets with no
/// native children) whose frames overlap: one drawn over another, as the
/// stacked sample columns were when they shrank to the pane's height.
fn overlapping_leaves(ui: &HeadlessUi) -> Vec<String> {
    let containers: std::collections::HashSet<WidgetId> = ui
        .widgets
        .values()
        .filter_map(|w| w.parent.container())
        .collect();
    let leaves: Vec<(WidgetId, aluminium::Rect)> = ui
        .widgets
        .keys()
        .copied()
        .filter(|&id| {
            !ui.is_hidden(id)
                && !containers.contains(&id)
                && !matches!(
                    ui.widget(id).kind,
                    WidgetKind::Surface | WidgetKind::Scroll | WidgetKind::SplitView
                )
        })
        .map(|id| (id, drawn_part(ui, id)))
        .filter(|(_, f)| f.width > 0.5 && f.height > 0.5)
        .collect();
    let mut out = Vec::new();
    for (i, (a, fa)) in leaves.iter().enumerate() {
        for (b, fb) in &leaves[i + 1..] {
            let x = fa.x.max(fb.x) < (fa.x + fa.width).min(fb.x + fb.width) - 0.5;
            let y = fa.y.max(fb.y) < (fa.y + fa.height).min(fb.y + fb.height) - 0.5;
            if x && y {
                let name = |id: &WidgetId| {
                    let w = ui.widget(*id);
                    format!("{:?} {:?}", w.kind, w.text)
                };
                out.push(format!("{} {fa:?} over {} {fb:?}", name(a), name(b)));
            }
        }
    }
    out.sort();
    out
}

/// At the 720x520 minimum, under every platform preset, no control on any
/// tab is cut off at the preview pane's edge or drawn over another (the kit column stacks under
/// the platform's), and no text, the token names included, is clipped.
#[test]
fn every_tab_fits_the_minimum_window() {
    use aluminium_testkit::polish::{mount_with, no_clipped_text, MountOptions};
    let spec = &playground::app().windows[0];
    let (w, h) = (spec.min_width, spec.min_height);
    for preset in Preset::ALL {
        let mut ui = HeadlessUi::with_metrics(playground::app(), PresetMetrics::new(preset));
        ui.resize(WINDOW, w, h);
        for tab in playground::PREVIEW_TABS {
            ui.choose_menu_item(&["View", tab.title()]).unwrap();
            assert_eq!(
                clipped_controls(&ui),
                Vec::<String>::new(),
                "{preset} {}: controls cut off at {w}x{h}",
                tab.title()
            );
            assert_eq!(
                overlapping_leaves(&ui),
                Vec::<String>::new(),
                "{preset} {}: widgets drawn over each other at {w}x{h}",
                tab.title()
            );
            let layout = mount_with(MountOptions::new(preset, (w, h)), move || {
                playground::window_view(tab)
            });
            let clipped: Vec<String> = no_clipped_text(&layout)
                .into_iter()
                .map(|v| v.message)
                .collect();
            assert_eq!(
                clipped,
                Vec::<String>::new(),
                "{preset} {}: clipped text at {w}x{h}",
                tab.title()
            );
        }
    }
}

/// Copy TOML, as the kit the clipboard holds.
fn copied_kit(ui: &mut HeadlessUi) -> DesignKit {
    ui.choose_menu_item(&["Kit", "Copy TOML"]).unwrap();
    DesignKit::from_toml(&ui.chrome.clipboard.clone().unwrap()).unwrap()
}

/// Erasing an optional colour removes its override: the field shows the
/// default and Copy TOML no longer carries the colour.
#[test]
fn erasing_an_optional_colour_clears_it() {
    let mut ui = HeadlessUi::new(playground::app());
    let danger = id(&ui, "kit.status.danger");
    ui.type_text(danger, "#123456");
    assert_eq!(
        copied_kit(&mut ui).status.danger,
        Some(Rgba::rgb(0x12, 0x34, 0x56))
    );
    ui.type_text(danger, "");
    assert_eq!(copied_kit(&mut ui).status.danger, None);
    assert_eq!(ui.widget(danger).text, "");
}

/// A name the user gave the kit survives editing its parameters; an edited
/// built-in kit is renamed Custom.
#[test]
fn editing_a_parameter_keeps_the_users_name() {
    let mut ui = HeadlessUi::new(playground::app());
    let name = id(&ui, "kit.name");
    let accent = id(&ui, "kit.accent");
    ui.type_text(accent, "#D6336C");
    assert_eq!(copied_kit(&mut ui).name, "Custom", "an edited Aluminium");
    ui.type_text(name, "Orchid");
    ui.type_text(accent, "#7048E8");
    assert_eq!(ui.widget(name).text, "Orchid");
    assert_eq!(copied_kit(&mut ui).name, "Orchid");
}

/// Loading a preset clears what a colour field could not parse: the
/// field shows the preset's colour and no error.
#[test]
fn a_preset_clears_a_colour_fields_error() {
    let mut ui = HeadlessUi::new(playground::app());
    let accent = id(&ui, "kit.accent");
    ui.type_text(accent, "oops");
    let errors = |ui: &HeadlessUi| {
        ui.widgets
            .iter()
            .filter(|(id, w)| w.text.contains("is not a colour") && !ui.is_hidden(**id))
            .count()
    };
    assert_eq!(errors(&ui), 1);
    ui.select(id(&ui, "kit.preset"), 2);
    assert_eq!(errors(&ui), 0, "Sorbet loaded, the error is gone");
    // Reset is there once the kit is edited.
    ui.type_text(id(&ui, "kit.status.danger"), "#123456");
    ui.type_text(accent, "oops");
    assert_eq!(errors(&ui), 1);
    ui.choose_menu_item(&["Kit", "Reset"]).unwrap();
    assert_eq!(errors(&ui), 0, "Reset loads the preset too");
}

/// POL-W10: the sample called the platform default has the controls the
/// platform chooses by itself, the same as an app that asks for nothing;
/// with native controls only it is called that.
#[test]
fn the_platform_default_is_the_automatic_choice() {
    use aluminium::headless::headless_capabilities;
    use aluminium::runtime::UiCore;
    use aluminium::theme::ControlStyle;
    use aluminium::{App, Slider, Switch, View, Window};
    /// `app` under `preset`; as Windows, with the shapes and corners that the
    /// drawn controls are made of, which its backend chooses by default, as
    /// its native ones take no sizes.
    fn mount(app: App, preset: Preset) -> HeadlessUi {
        let mut caps = headless_capabilities();
        if preset == Preset::Windows {
            caps.control_sizes = false;
            caps.shapes = true;
            caps.surface_corner_radii = true;
        }
        let core = UiCore::new(app.theme(preset.theme()));
        core.set_metrics(PresetMetrics::new(preset));
        let mut ui = HeadlessUi::from_core(core, caps);
        let batch = ui.core().init();
        ui.apply_mutations(batch);
        ui
    }
    /// The kinds that show a slider and a switch under `preset`.
    fn kinds(preset: Preset, tier: Option<ControlStyle>) -> Vec<WidgetKind> {
        let app = App::new()
            .theme(preset.theme())
            .window(Window::new("", move || {
                let controls = aluminium::Column::new()
                    .child(Slider::new(0.0, 1.0).test_id("native.level"))
                    .child(Switch::new().test_id("native.sync"));
                match tier {
                    Some(tier) => aluminium::ThemeScope::control_style(tier, controls).into(),
                    None => View::from(controls),
                }
            }));
        of(&mount(app, preset))
    }
    fn of(ui: &HeadlessUi) -> Vec<WidgetKind> {
        ["native.level", "native.sync"]
            .map(|t| ui.widget(id(ui, t)).kind)
            .to_vec()
    }
    assert_ne!(
        kinds(Preset::Windows, None),
        kinds(Preset::Windows, Some(ControlStyle::Native)),
        "Windows draws these controls by default"
    );
    for preset in Preset::ALL {
        let mut ui = mount(playground::app(), preset);
        assert!(ui.find_by_text("Platform default").is_some(), "{preset}");
        assert_eq!(of(&ui), kinds(preset, None), "{preset}: the default");
        ui.choose_menu_item(&["View", "Native Controls Only"])
            .unwrap();
        assert!(ui.find_by_text("Platform default").is_none(), "{preset}");
        assert!(ui.find_by_text("Forced native").is_some(), "{preset}");
        let native = kinds(preset, Some(ControlStyle::Native));
        assert_eq!(of(&ui), native, "{preset}: forced native");
    }
}

/// The grouped form paints its section behind its fields. The scroll view
/// can still contain a control that runs past that section's trailing edge.
#[test]
fn segmented_parameters_fit_their_cards_with_and_without_a_scroll_bar() {
    use aluminium_core::metrics::{ControlMetrics, DefaultMetrics, PlatformMetrics, ScrollMetrics};
    use aluminium_core::{Appearance, ControlSize, SystemColor, TextStyle};

    struct Bars(f32);
    impl PlatformMetrics for Bars {
        fn scroll_metrics(&self) -> ScrollMetrics {
            ScrollMetrics::new(self.0, false)
        }
        fn control_metrics(&self, kind: WidgetKind, size: ControlSize) -> ControlMetrics {
            DefaultMetrics.control_metrics(kind, size)
        }
        fn body_font(&self) -> TextStyle {
            DefaultMetrics.body_font()
        }
        fn system_color(&self, color: SystemColor, appearance: Appearance) -> Rgba {
            DefaultMetrics.system_color(color, appearance)
        }
        fn platform(&self) -> Platform {
            DefaultMetrics.platform()
        }
    }

    let mut ui = HeadlessUi::with_metrics(playground::app(), Bars(0.0));
    let controls = ["kit.appearance", "kit.radius.style"];
    let natural = controls.map(|key| ui.widget(id(&ui, key)).frame);
    for gutter in [0.0, 17.0, 0.0] {
        ui.core().set_metrics(Bars(gutter));
        ui.flush();
        for width in [720.0, 1024.0, 1100.0] {
            ui.resize(WINDOW, width, 600.0);
            for (key, initial) in controls.into_iter().zip(natural) {
                let control = ui.widget(id(&ui, key));
                let frame = control.frame;
                assert_eq!(
                    (frame.width, frame.height),
                    (initial.width, initial.height),
                    "{key}"
                );
                let card = ui
                    .widgets
                    .values()
                    .find(|w| {
                        w.parent == control.parent
                            && w.kind == WidgetKind::Surface
                            && w.frame.x < frame.x
                            && w.frame.y <= frame.y
                            && w.frame.y + w.frame.height >= frame.y + frame.height
                    })
                    .expect("section background")
                    .frame;
                assert!(
                    frame.x + frame.width <= card.x + card.width,
                    "{key} at {width} with {gutter} gutter: {frame:?} outside {card:?}"
                );
            }
        }
    }
}
