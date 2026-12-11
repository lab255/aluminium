//! Accessibility snapshot of the gallery, built headlessly.
//!
//! The expected trees live next to this file. After an intentional change,
//! regenerate them with `ALUMINIUM_BLESS=1 cargo test -p gallery-rs` and
//! review the diff.

#[allow(dead_code)]
#[path = "../src/main.rs"]
mod gallery;

use aluminium::headless::HeadlessUi;
use aluminium::prelude::*;
use aluminium::WindowId;
use std::path::Path;

fn gallery_ui() -> HeadlessUi {
    // The same window the example opens.
    HeadlessUi::new(
        App::new().window(Window::new("Aluminium Gallery", gallery::ui).size(760.0, 560.0)),
    )
}

fn check_snapshot(name: &str, actual: &str) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(name);
    if std::env::var_os("ALUMINIUM_BLESS").is_some() {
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

/// Every interactive widget in the gallery has an accessible name. There
/// are no intentional exceptions: a new unlabeled control fails here.
#[test]
fn every_interactive_gallery_widget_is_labeled() {
    let mut ui = gallery_ui();
    assert_eq!(ui.unlabeled_interactive(), Vec::new(), "regular layout");
    // The compact layout rebuilds the sections in one column.
    ui.resize(WindowId(1), 400.0, 560.0);
    assert_eq!(ui.unlabeled_interactive(), Vec::new(), "compact layout");
}

#[test]
fn gallery_a11y_tree_matches_snapshot() {
    let mut ui = gallery_ui();
    check_snapshot("a11y_tree_regular.txt", &ui.a11y_tree());
    ui.resize(WindowId(1), 400.0, 560.0);
    check_snapshot("a11y_tree_compact.txt", &ui.a11y_tree());
}
