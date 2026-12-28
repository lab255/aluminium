//! Runtime tests that need crate-private state (the reactive runtime's
//! per-call state, the build context) or a core driven directly.

mod background;
mod cells;
mod controlled;
mod emit_order;
mod growth;
mod handle;
mod ime;
mod keyed_typing;
mod metrics;
mod panic_safety;
mod quit;
mod rereview;
mod review;
mod scale;
mod select;
mod shell_ops;
mod theme_at;
mod windows;

/// Every unit test of the core once more with an ops client's composite in
/// it: an app's own views do not notice. (The composites' own tests have
/// clients of their own.)
#[cfg(debug_assertions)] // the core writes no batches down without
#[test]
fn detached_client_changes_no_batch() {
    let skip = [
        "detached_client",
        "tree::composite",
        "aluminium_theme_golden",
    ];
    // What they are about is no batch: work posted from other threads, a
    // core that is gone, a panic.
    let silent = [
        "runtime.tests.background.a_disposed_signal_is_ignored",
        "runtime.tests.background.a_setter_made_off_the_ui_thread_panics_at_construction",
        "runtime.tests.background.a_setter_outliving_its_core_reports_closed",
        "runtime.tests.background.many_workers_keep_their_order_per_thread",
        "runtime.tests.background.writes_racing_the_last_cores_drop_report_closed",
        "runtime.tests.handle.a_failing_batch_is_reported_and_the_rest_of_it_skipped",
        "runtime.tests.handle.a_handle_outliving_its_core_is_refused",
        "runtime.tests.handle.a_waker_is_called_for_each_post_from_any_thread",
        "runtime.tests.metrics.the_metrics_accessor_reports_the_default_until_a_backend_sets_its_own",
        "runtime.tests.rereview.a_wake_runs_a_budget_of_closures_and_asks_for_another_turn",
        "runtime.tests.review.a_post_racing_the_close_is_never_stranded",
        "theme.tests.a_caught_panic_in_a_scoped_build_leaves_no_theme_behind",
    ];
    let sent = crate::headless::rust_views_ignore_an_ops_client(&skip, &silent);
    assert!(sent > 300, "{sent} tests send batches");
}
