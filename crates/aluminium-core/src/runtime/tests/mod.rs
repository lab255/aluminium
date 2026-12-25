//! Runtime tests that need crate-private state (the reactive runtime's
//! per-call state, the build context) or a core driven directly.

mod background;
mod controlled;
mod emit_order;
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
#[test]
fn detached_client_changes_no_batch() {
    let sent = crate::headless::rust_views_ignore_an_ops_client(&[
        "detached_client",
        "tree::composite",
        "aluminium_theme_golden",
    ]);
    assert!(sent > 300, "{sent} tests send batches");
}
