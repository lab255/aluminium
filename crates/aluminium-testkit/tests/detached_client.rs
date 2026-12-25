//! The Rust examples' tests once more, with an ops client's composite in
//! every core: the apps do not notice it (see
//! `headless::rust_views_ignore_an_ops_client`).

#[path = "example_behaviour.rs"]
mod example_behaviour;
#[path = "examples.rs"]
mod examples;

#[cfg(debug_assertions)] // the core writes no batches down without
#[test]
fn detached_client_changes_no_batch() {
    let sent = aluminium_core::headless::rust_views_ignore_an_ops_client(&["detached_client"], &[]);
    assert!(sent >= 4, "{sent} tests send batches");
}
