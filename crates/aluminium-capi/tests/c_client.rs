//! A C program linked against the built library, run end to end: the
//! handle-only callback contract through `alu_app_run` on the headless
//! backend, and callback deferral scoped to the delivering app
//! (`tests/c/client.c`).
//!
//! `cargo test` does not build the cdylib, so this builds it with a nested
//! `cargo build` into its own target directory (under the test's scratch
//! directory, so it is reused between runs and never contends for the
//! outer build's lock).

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// Build the cdylib and return the directory it is in.
fn build_library() -> PathBuf {
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("c-client-target");
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let built = Command::new(cargo)
        .args(["build", "-p", "aluminium-capi", "--lib", "--locked"])
        .arg("--target-dir")
        .arg(&target)
        .current_dir(root())
        .output()
        .expect("run cargo build");
    assert!(
        built.status.success(),
        "building the aluminium-capi cdylib failed:\n{}",
        String::from_utf8_lossy(&built.stderr)
    );
    target.join("debug")
}

/// The first C compiler on the path.
fn compiler() -> Option<&'static str> {
    let candidates: &[&str] = if cfg!(windows) {
        &["clang", "clang-cl"]
    } else {
        &["cc", "clang", "gcc"]
    };
    candidates
        .iter()
        .copied()
        .find(|cc| Command::new(cc).arg("--version").output().is_ok())
}

#[test]
fn a_linked_c_client_follows_the_handle_only_callback_contract() {
    let Some(cc) = compiler() else {
        // CI runners have one; a missing compiler there is a failure.
        assert!(
            std::env::var_os("CI").is_none(),
            "no C compiler found on a CI runner"
        );
        eprintln!("no C compiler found; skipping the linked C client");
        return;
    };
    let lib = build_library();
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("c-client");
    std::fs::create_dir_all(&out).expect("scratch dir");
    let exe = out.join(if cfg!(windows) {
        "client.exe"
    } else {
        "client"
    });
    let mut compile = Command::new(cc);
    compile
        .arg("-I")
        .arg(root().join("include"))
        .arg(root().join("tests/c/client.c"))
        .arg("-o")
        .arg(&exe);
    if cfg!(windows) {
        compile.arg(lib.join("aluminium_capi.dll.lib"));
    } else {
        compile
            .args(["-std=c99", "-Wall", "-Werror", "-pthread"])
            .arg("-L")
            .arg(&lib)
            .arg("-laluminium_capi")
            .arg(format!("-Wl,-rpath,{}", lib.display()));
    }
    let compiled = compile.output().expect("run the C compiler");
    assert!(
        compiled.status.success(),
        "the C client does not build:\n{}",
        String::from_utf8_lossy(&compiled.stderr)
    );

    let mut run = Command::new(&exe);
    if cfg!(windows) {
        let path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths = vec![lib.clone()];
        paths.extend(std::env::split_paths(&path));
        run.env("PATH", std::env::join_paths(paths).expect("PATH"));
    }
    // The headless backend, whatever the environment says.
    let output = run.output().expect("run the C client");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success(),
        "the C client reported failures:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(stdout.contains("0 failure(s)"), "{stdout}");
    assert!(
        stdout.contains("ok: callback: other app, bad op (not deferred)"),
        "{stdout}"
    );
    assert!(stdout.contains("events: "), "{stdout}");
}
