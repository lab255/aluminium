//! The reconciler oracle (see `aluminium_testkit::oracle`): 1,000 random
//! cases by default, each a random view tree and up to six incremental
//! changes, compared strictly with a fresh mount after every change.

use aluminium_core::headless::HeadlessUi;
use aluminium_core::{NativeParent, Rgba, WidgetId};
use aluminium_testkit::oracle::{
    self, check_case, live_mounts, CaseOptions, Change, Model, Node, OracleConfig, Placement,
    ACCENT, STEP_LABEL,
};
use std::collections::HashMap;
use std::time::Instant;

#[test]
fn incremental_updates_match_a_fresh_mount() {
    let config = OracleConfig::from_env();
    let started = Instant::now();
    let outcome = oracle::run(config);
    let elapsed = started.elapsed();
    let outcome = outcome.unwrap_or_else(|report| panic!("{report}"));
    // Printed with --nocapture.
    println!(
        "reconciler oracle: {} cases, seed {:#x}, {:.2?}",
        outcome.cases, config.seed, elapsed
    );
}

fn quick(cases: u32) -> OracleConfig {
    OracleConfig {
        cases,
        perturb: None,
        ..OracleConfig::from_env()
    }
}

fn label(text: &'static str) -> Node {
    Node::Label {
        text,
        bold: false,
        size: None,
        color: None,
        wrap: false,
    }
}

fn model(root: Node) -> Model {
    Model {
        root,
        lists: [Vec::new(), Vec::new()],
        dyns: [Node::Divider, Node::Divider],
    }
}

fn row(children: Vec<Node>) -> Node {
    Node::Row { gap: 0, children }
}

/// A case that updates an existing widget's frame (a label in a row sizes
/// to its text) and removes nothing.
fn resize_label() -> (Model, Vec<Change>) {
    (
        model(row(vec![label("a")])),
        vec![Change::Root(row(vec![label("a b c d e f g h")]))],
    )
}

/// Every mount the oracle makes is torn down: after passing cases, after a
/// case that panics mid-way, after one whose initial mount panics during
/// construction, and after a failing run, including every attempt proptest
/// makes while shrinking it.
#[test]
fn every_oracle_mount_is_torn_down() {
    assert_eq!(live_mounts(), 0);
    let (initial, changes) = resize_label();
    check_case(&initial, &changes, CaseOptions::default()).unwrap();
    assert_eq!(live_mounts(), 0, "after a passing case");

    // Slot 9 does not exist: applying the change panics mid-case.
    let panicked = check_case(
        &model(Node::Divider),
        &[Change::Dyn(9, Node::Divider)],
        CaseOptions::default(),
    );
    assert!(panicked.unwrap_err().contains("out of bounds"));
    assert_eq!(live_mounts(), 0, "after a case that panics mid-way");

    fn tamper(ui: &mut HeadlessUi, _: &HashMap<WidgetId, Placement>) {
        for w in ui.widgets.values_mut() {
            if w.text == STEP_LABEL {
                w.text = "tampered".into();
            }
        }
    }
    let failed = oracle::run(OracleConfig {
        perturb: Some(tamper),
        ..quick(20)
    });
    assert!(failed.unwrap_err().contains("tampered"));
    assert_eq!(live_mounts(), 0, "after a failing, shrunk run");

    // Building the initial view panics inside `HeadlessUi::new`, before
    // the mount could be returned (Astra's leak: 2 scopes, 7 signals and an
    // effect). A panic inside the core also leaves this thread's reactive
    // runtime unusable (a core issue), so this comes last; `oracle::run`
    // checks every case on a fresh thread for that reason.
    let unbuildable = check_case(
        &model(Node::KeyedSlot(9)),
        &[Change::Root(Node::Divider)],
        CaseOptions::default(),
    );
    assert!(unbuildable.unwrap_err().contains("out of bounds"));
    assert_eq!(live_mounts(), 0, "after a mount that panics while built");

    // `run` is unaffected: its cases get their own threads and runtimes.
    oracle::run(quick(5)).unwrap();
}

/// Astra's reproduction: a one-point x-offset on every frame a step
/// updates. On a case with no removal at all, the oracle passes without the
/// fault and fails with it.
#[test]
fn a_layout_regression_fails_the_oracle() {
    fn shift_updated_frames(ui: &mut HeadlessUi, before: &HashMap<WidgetId, Placement>) {
        for (id, w) in ui.widgets.iter_mut() {
            if before.get(id).is_some_and(|p| p.frame != w.frame) {
                w.frame.x += 1.0;
            }
        }
    }
    let (initial, changes) = resize_label();
    check_case(&initial, &changes, CaseOptions::default()).unwrap();
    let faulty = CaseOptions {
        perturb: Some(shift_updated_frames),
    };
    let report = check_case(&initial, &changes, faulty).unwrap_err();
    assert!(report.contains("in layout only"), "{report}");
    assert!(report.contains("x: 1.0"), "{report}");
}

/// Siblings are compared in native order. The fault swaps the contents
/// (and frames) of the first two native children of the window, so the
/// widgets are geometrically where a fresh mount puts them, but in the
/// wrong native order. Ordering siblings by geometry, as the oracle did
/// before the protocol had an insert position, does not see this.
#[test]
fn a_sibling_order_regression_fails_the_oracle() {
    fn swap_first_two(ui: &mut HeadlessUi, _: &HashMap<WidgetId, Placement>) {
        let window = *ui.windows.keys().min().expect("a window");
        let children = ui.native_children(NativeParent::Window(window));
        let (a, b) = (children[0], children[1]);
        let first = ui.widgets.remove(&a).expect("first child");
        let second = ui.widgets.insert(b, first).expect("second child");
        ui.widgets.insert(a, second);
    }
    let initial = model(row(vec![label("a"), label("b")]));
    let changes = [Change::Root(row(vec![label("a"), label("b"), label("c")]))];
    check_case(&initial, &changes, CaseOptions::default()).unwrap();
    let faulty = CaseOptions {
        perturb: Some(swap_first_two),
    };
    let report = check_case(&initial, &changes, faulty).unwrap_err();
    assert!(!report.contains("in layout only"), "{report}");
}

/// WS-2A's `ThemeScope` is in the oracle's trees. A `Dyn` inside a scope
/// rebuilds an accent-coloured label, and the result must match a fresh
/// mount. The fresh mount itself must resolve the accent through the scope
/// (`rgb(200, 0, 0)`), not the app theme, or the generated scopes would
/// test nothing.
#[test]
fn a_rebuild_inside_a_theme_scope_resolves_the_scope_accent() {
    let accent_label = |text| Node::Label {
        text,
        bold: false,
        size: None,
        color: Some(ACCENT),
        wrap: false,
    };
    let scoped = Model {
        root: Node::Themed {
            accent: 200,
            child: Box::new(Node::DynSlot(0)),
        },
        lists: [Vec::new(), Vec::new()],
        dyns: [accent_label("a"), Node::Divider],
    };
    let changes = [Change::Dyn(0, accent_label("bb"))];
    check_case(&scoped, &changes, CaseOptions::default()).unwrap();

    let ui = HeadlessUi::new(oracle::app(&scoped));
    let colors: Vec<Option<Rgba>> = ui
        .widgets
        .values()
        .filter(|w| w.text == "a")
        .map(|w| w.text_color)
        .collect();
    assert_eq!(colors, [Some(Rgba::rgb(200, 0, 0))]);
}
