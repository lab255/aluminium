//! The gallery's accessibility: every interactive widget on every page has
//! an accessible name, and each page's accessibility tree is snapshotted
//! (WAVE4B §3.2 acceptance).
//!
//! The expected trees live in `tests/a11y/`. After an intentional change,
//! regenerate them with `ALUMINIUM_BLESS=1 cargo test -p gallery-rs --test
//! a11y` and review the diff.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod gallery;
mod support;

use aluminium::headless::HeadlessUi;
use gallery::Destination;
use std::path::Path;
use support::{go, mount, W};

fn check_snapshot(name: &str, actual: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("a11y");
    let path = dir.join(name);
    if std::env::var_os("ALUMINIUM_BLESS").is_some() {
        std::fs::create_dir_all(&dir).expect("create the snapshot directory");
        std::fs::write(&path, actual).expect("write snapshot");
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
        // A Windows checkout with `core.autocrlf` turns the snapshot's
        // newlines into CRLF; the tree itself always uses LF.
        .replace("\r\n", "\n");
    assert_eq!(
        actual, expected,
        "accessibility tree differs from {name}; rerun with ALUMINIUM_BLESS=1 to update it"
    );
}

/// Unlabelled interactive widgets that another workstream owns: the
/// composed tab strip of `Tabs` (a radio-group surface) has no accessible
/// name, and the app cannot give it one (WS-10, requested for WS-10B2).
/// Each entry must still happen, so it is deleted when the fix lands.
fn known_unlabeled(ui: &HeadlessUi, page: Destination) -> usize {
    let tab_strips = ui
        .unlabeled_interactive()
        .into_iter()
        .filter(|id| {
            ui.snapshot(*id)
                .is_some_and(|s| s.a11y_role.as_deref() == Some("radio-group"))
        })
        .count();
    if page == Destination::Navigation {
        assert_eq!(
            tab_strips, 1,
            "the Tabs strip is labelled now: delete this known exception"
        );
    }
    tab_strips
}

fn unlabeled(ui: &HeadlessUi, page: Destination) -> Vec<String> {
    let known = known_unlabeled(ui, page);
    let all: Vec<String> = ui
        .unlabeled_interactive()
        .into_iter()
        .filter(|id| {
            ui.snapshot(*id)
                .is_none_or(|s| s.a11y_role.as_deref() != Some("radio-group"))
        })
        .map(|id| format!("{:?} {:?}", ui.widget(id).kind, ui.widget(id).text))
        .collect();
    assert!(known <= 1, "{page:?}: {known} unlabelled tab strips");
    all
}

#[test]
fn every_interactive_widget_on_every_page_is_labeled() {
    let mut ui = mount();
    for page in Destination::ALL {
        go(&mut ui, page);
        assert_eq!(unlabeled(&ui, page), Vec::<String>::new(), "{page:?}");
    }
    // At the minimum size the sidebar collapses; the page is still the
    // last one chosen.
    let (w, h) = (480.0, 400.0);
    ui.resize(W, w, h);
    assert_eq!(
        unlabeled(&ui, Destination::Kit),
        Vec::<String>::new(),
        "compact"
    );
}

#[test]
fn each_page_matches_its_accessibility_snapshot() {
    let mut ui = mount();
    for page in Destination::ALL {
        go(&mut ui, page);
        check_snapshot(&format!("{}.txt", page.id()), &ui.a11y_tree());
    }
    ui.resize(W, 480.0, 400.0);
    check_snapshot("compact.txt", &ui.a11y_tree());
}
