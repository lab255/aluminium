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

/// The page's unlabelled interactive widgets, as `kind "text"`.
fn unlabeled(ui: &HeadlessUi) -> Vec<String> {
    ui.unlabeled_interactive()
        .into_iter()
        .map(|id| format!("{:?} {:?}", ui.widget(id).kind, ui.widget(id).text))
        .collect()
}

#[test]
fn every_interactive_widget_on_every_page_is_labeled() {
    let mut ui = mount();
    for page in Destination::ALL {
        go(&mut ui, page);
        assert_eq!(unlabeled(&ui), Vec::<String>::new(), "{page:?}");
    }
    // At the minimum size the sidebar collapses; the page is still the
    // last one chosen.
    let (w, h) = (480.0, 400.0);
    ui.resize(W, w, h);
    assert_eq!(unlabeled(&ui), Vec::<String>::new(), "compact");
}

#[test]
fn each_page_matches_its_accessibility_snapshot() {
    let mut ui = mount();
    for page in Destination::ALL {
        go(&mut ui, page);
        check_snapshot(&format!("{}.txt", page.id()), &ui.a11y_tree());
    }
}

/// A scene's name, its page, and what reaches it from the page.
type Scene = (&'static str, Destination, fn(&mut HeadlessUi));

/// The scenes that are not a page at rest, each with its snapshot and no
/// unlabelled control: the `compact` scene (Lists at the minimum size),
/// the open dialog, the validation error and the Undo toast.
#[test]
fn each_transient_scene_matches_its_accessibility_snapshot() {
    use aluminium::inspect::NativeAction;
    let scenes: [Scene; 4] = [
        ("compact", Destination::Lists, |ui| {
            ui.resize(W, 480.0, 400.0)
        }),
        ("dialogs-dialog", Destination::Dialogs, |ui| {
            let target = ui.find_by_test_id("dialogs.dialog").expect("the trigger");
            ui.perform(target, &NativeAction::Click).expect("a click");
        }),
        ("forms-error", Destination::Forms, |ui| {
            let field = ui.find_by_test_id("forms.email.error").expect("the field");
            ui.perform(field, &NativeAction::SetText("not-an-email".into()))
                .expect("typing");
        }),
        ("feedback-toast", Destination::Feedback, |ui| {
            let target = ui
                .find_by_test_id("feedback.toast-undo")
                .expect("the trigger");
            ui.perform(target, &NativeAction::Click).expect("a click");
        }),
    ];
    for (name, page, act) in scenes {
        let mut ui = mount();
        go(&mut ui, page);
        act(&mut ui);
        assert_eq!(unlabeled(&ui), Vec::<String>::new(), "{name}");
        check_snapshot(&format!("{name}.txt"), &ui.a11y_tree());
    }
}
