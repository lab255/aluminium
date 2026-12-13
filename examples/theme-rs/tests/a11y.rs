//! Accessibility of the kit playground, scene by scene.
//!
//! Every visual scene of `tests/visual/scenes/theme.scenes` (and the
//! initial window) is replayed headlessly. Under each platform preset no
//! interactive widget may lack an accessible name, and the accessibility
//! tree must match its snapshot in `tests/a11y/<scene>.txt`. After an
//! intentional change, regenerate the snapshots with
//! `ALUMINIUM_BLESS=1 cargo test -p theme-rs --test a11y` and review the
//! diff.

use aluminium::headless::HeadlessUi;
use aluminium_testkit::headless::HeadlessTarget;
use aluminium_testkit::polish::{Preset, PresetMetrics};
use aluminium_testkit::scenario;
use aluminium_testkit::visual::scenes::{self, Scene};
use std::path::Path;

/// The playground's scenes: its initial window and every named state.
fn theme_scenes() -> Vec<Scene> {
    let all = scenes::all().expect("the scene files parse");
    let theme: Vec<Scene> = all
        .into_iter()
        .filter(|s| s.example == "theme-rs")
        .collect();
    assert!(theme.len() >= 10, "{} theme scenes", theme.len());
    theme
}

/// `scene` replayed headlessly; under `preset`'s metrics when given, else
/// the default headless core.
fn replay(scene: &Scene, preset: Option<Preset>) -> HeadlessTarget {
    let scenario = scene.scenario();
    let mut target = HeadlessTarget::for_scenario(&scenario);
    if let Some(preset) = preset {
        target.ui.core().set_metrics(PresetMetrics::new(preset));
        target.ui.flush();
    }
    scenario::run(&scenario, &mut target).unwrap_or_else(|e| panic!("{}: {e:?}", scene.name()));
    target
}

/// The unlabeled interactive widgets of `ui`, described.
fn unlabeled(ui: &HeadlessUi) -> Vec<String> {
    ui.unlabeled_interactive()
        .into_iter()
        .map(|id| {
            let w = ui.widget(id);
            format!("{id} {:?} {:?}", w.kind, w.text)
        })
        .collect()
}

/// No scene, under any platform preset, has an interactive widget without
/// an accessible name (#53 round 1: the sample's radio group, slider and
/// segmented control had none, in both preview columns).
#[test]
fn every_scene_names_every_interactive_widget() {
    let mut failures = Vec::new();
    for scene in theme_scenes() {
        for preset in Preset::ALL {
            let target = replay(&scene, Some(preset));
            let missing = unlabeled(&target.ui);
            if !missing.is_empty() {
                failures.push(format!("{} under {preset}: {missing:?}", scene.name()));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Each scene's accessibility tree matches its snapshot.
#[test]
fn every_scene_matches_its_accessibility_snapshot() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/a11y");
    let bless = std::env::var_os("ALUMINIUM_BLESS").is_some();
    if bless {
        std::fs::create_dir_all(&dir).expect("create tests/a11y");
    }
    let mut failures = Vec::new();
    for scene in theme_scenes() {
        let tree = replay(&scene, None).ui.a11y_tree();
        let path = dir.join(format!("{}.txt", scene.name()));
        if bless {
            std::fs::write(&path, &tree).expect("write snapshot");
            continue;
        }
        let expected = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
            // A Windows checkout with `core.autocrlf` turns the snapshot's
            // newlines into CRLF; the tree itself always uses LF.
            .replace("\r\n", "\n");
        if tree != expected {
            failures.push(scene.name());
        }
    }
    assert!(
        failures.is_empty(),
        "accessibility trees differ from tests/a11y for {failures:?}; \
         rerun with ALUMINIUM_BLESS=1 and review the diff"
    );
}
