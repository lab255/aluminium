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
