//! The gallery's tests once more, with an ops client's composite in every
//! core: the app does not notice it (see
//! `headless::rust_views_ignore_an_ops_client`).

// Each file brings the app and its helpers.
#![allow(clippy::duplicate_mod)]

#[path = "a11y.rs"]
mod a11y;
#[path = "polish.rs"]
mod polish;
#[path = "shell.rs"]
mod shell;
#[path = "tables.rs"]
mod tables;

#[cfg(debug_assertions)] // the core writes no batches down without
#[test]
fn detached_client_changes_no_batch() {
    let sent = aluminium::headless::rust_views_ignore_an_ops_client(&["detached_client"], &[]);
    assert!(sent > 20, "{sent} tests send batches");
}
