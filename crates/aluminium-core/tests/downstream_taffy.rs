//! An app outside this workspace gets the vendored taffy with the
//! measure-cache fix (WS-9 Phase D), not registry taffy.
//!
//! A `[patch]` in the workspace root only applies to builds rooted here: an
//! app depending on aluminium-core resolved plain taffy 0.12.2, whose
//! measurements grow exponentially with nesting depth (10, 382 and 6,142
//! for one label in 1, 6 and 10 columns). aluminium-core therefore depends
//! on the fix as its own package, `aluminium-taffy`. This test generates
//! such an app in a temporary directory and asks Cargo what it resolves;
//! `layout_cost_tests.rs` pins the flat measurement counts of that
//! package.

use std::path::{Path, PathBuf};
use std::process::Command;

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

/// A directory that goes with this, also when the test fails.
struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn an_app_outside_the_workspace_resolves_the_patched_taffy() {
    let root = workspace_root();
    let app = std::env::temp_dir().join(format!("alu-downstream-taffy-{}", std::process::id()));
    let _scratch = Scratch(app.clone());
    std::fs::create_dir_all(app.join("src")).expect("app dir");
    assert!(
        !app.starts_with(&root),
        "the app must live outside the workspace"
    );
    let core = root.join("crates/aluminium-core");
    std::fs::write(
        app.join("Cargo.toml"),
        format!(
            "[package]\nname = \"downstream-app\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n\
             [dependencies]\naluminium-core = {{ path = {:?} }}\n\n[workspace]\n",
            core.display().to_string()
        ),
    )
    .expect("Cargo.toml");
    std::fs::write(app.join("src/main.rs"), "fn main() {}\n").expect("main.rs");
    // The workspace's lockfile pins the same registry versions, so Cargo
    // resolves offline.
    std::fs::copy(root.join("Cargo.lock"), app.join("Cargo.lock")).expect("Cargo.lock");

    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args([
            "metadata",
            "--format-version",
            "1",
            "--offline",
            "--manifest-path",
        ])
        .arg(app.join("Cargo.toml"))
        .output()
        .expect("run cargo metadata");
    assert!(
        out.status.success(),
        "cargo metadata failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let metadata = String::from_utf8(out.stdout).expect("utf-8");
    assert!(
        metadata.contains(r#""name":"aluminium-taffy""#),
        "the app does not resolve aluminium-taffy"
    );
    assert!(
        !metadata.contains(r#""name":"taffy","version""#),
        "the app resolves registry taffy, without the cache fix"
    );
}
