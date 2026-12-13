//! D1's build-time opt-out reaches applications: the public `aluminium`
//! crate forwards an `adwaita` feature (on by default) to this backend's
//! `libadwaita` feature, so an app built with `default-features = false`
//! does not need libadwaita at all.
//!
//! Asked of Cargo itself (offline), on Linux, where the Linux-only
//! dependencies' sources are there to resolve.

#![cfg(target_os = "linux")]

use std::process::Command;

/// Whether `aluminium`, built for Linux with `features`, depends on
/// libadwaita.
fn pulls_in_libadwaita(features: &[&str]) -> bool {
    let workspace = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let output = Command::new(env!("CARGO"))
        .current_dir(workspace)
        .args([
            "tree",
            "--offline",
            "--locked",
            "--target",
            "x86_64-unknown-linux-gnu",
            "-p",
            "aluminium",
            "-e",
            "normal",
            "-i",
            "libadwaita",
        ])
        .args(features)
        .output()
        .expect("cargo runs");
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() {
        return true;
    }
    // `-i` names no package in the graph: it is not a dependency.
    assert!(
        stderr.contains("did not match any packages"),
        "cargo tree failed: {stderr}"
    );
    false
}

#[test]
fn aluminium_forwards_the_adwaita_feature() {
    assert!(pulls_in_libadwaita(&[]), "on by default");
    assert!(
        !pulls_in_libadwaita(&["--no-default-features"]),
        "default-features = false drops libadwaita"
    );
    assert!(
        pulls_in_libadwaita(&["--no-default-features", "--features", "adwaita"]),
        "the `adwaita` feature brings it back"
    );
}
