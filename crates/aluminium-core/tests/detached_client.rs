//! The Rust runtime's tests once more, with an ops client's composite in
//! every core: an app's own views do not notice it (see
//! `headless::rust_views_ignore_an_ops_client`). Not `log_sender`, whose
//! threads race into batches that differ from run to run.

// Each file brings its own `common`.
#![allow(clippy::duplicate_mod)]

macro_rules! runtime_tests {
    ($($name:ident: $file:literal),* $(,)?) => {
        $(#[path = $file] mod $name;)*
    };
}

runtime_tests!(
    chrome: "chrome.rs",
    interaction: "interaction.rs",
    layout: "layout.rs",
    lifecycle: "lifecycle.rs",
    menus: "menus.rs",
    order: "order.rs",
    presentation: "presentation.rs",
    reactivity: "reactivity.rs",
    reconcile: "reconcile.rs",
    removal_layout: "removal_layout.rs",
    teardown: "teardown.rs",
    typed_overrides: "typed_overrides.rs",
    visual_layer: "visual_layer.rs",
    widgets: "widgets.rs",
    windows: "windows.rs",
);

#[cfg(debug_assertions)] // the core writes no batches down without
#[test]
fn detached_client_changes_no_batch() {
    let sent = aluminium_core::headless::rust_views_ignore_an_ops_client(&["detached_client"], &[]);
    assert!(sent > 200, "{sent} tests send batches");
}
