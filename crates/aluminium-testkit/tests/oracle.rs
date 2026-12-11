//! The reconciler oracle (see `aluminium_testkit::oracle`): 1,000 random
//! cases by default, each a random view tree and up to six incremental
//! changes, compared with a fresh mount after every change.

use aluminium_testkit::oracle::{self, OracleConfig};
use std::time::Instant;

#[test]
fn incremental_updates_match_a_fresh_mount() {
    let config = OracleConfig::from_env();
    let started = Instant::now();
    let outcome = oracle::run(config);
    let elapsed = started.elapsed();
    let outcome = outcome.unwrap_or_else(|report| panic!("{report}"));
    // Printed with --nocapture; CI runs this test that way.
    println!(
        "reconciler oracle: {} cases, seed {:#x}, strict layout {}, {:.2?}; \
         {} steps differed only in layout (known stale-layout core bug)",
        outcome.cases, config.seed, config.strict_layout, elapsed, outcome.stale_layout_steps
    );
}

fn quick(cases: u32) -> OracleConfig {
    OracleConfig {
        cases,
        strict_layout: false,
        perturb: None,
        ..OracleConfig::from_env()
    }
}

/// Every mount the oracle makes is torn down: after passing cases, after a
/// case that panics, and after a failing run, including every attempt
/// proptest makes while shrinking it.
#[test]
fn every_oracle_mount_is_torn_down() {
    use aluminium_core::headless::HeadlessUi;
    use aluminium_testkit::oracle::{
        check_case, live_mounts, CaseOptions, Change, Model, Node, Placement, STEP_LABEL,
    };
    use std::collections::HashMap;

    assert_eq!(live_mounts(), 0);
    oracle::run(quick(50)).unwrap();
    assert_eq!(live_mounts(), 0, "after passing cases");

    let model = Model {
        root: Node::Divider,
        lists: [Vec::new(), Vec::new()],
        dyns: [Node::Divider, Node::Divider],
    };
    // Slot 9 does not exist: applying the change panics mid-case.
    let panicked = check_case(
        &model,
        &[Change::Dyn(9, Node::Divider)],
        CaseOptions::default(),
    );
    assert!(panicked.unwrap_err().contains("out of bounds"));
    assert_eq!(live_mounts(), 0, "after a panicking case");

    fn tamper(ui: &mut HeadlessUi, _: &HashMap<aluminium_core::WidgetId, Placement>) {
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
}
