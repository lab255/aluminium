//! Generated files are up to date: the C header (cbindgen over
//! `src/lib.rs`) and the JS package's schema module and wire types (from
//! the core's traced types). `ALUMINIUM_BLESS=1` rewrites them.

use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

/// Compare `actual` with the committed file, or rewrite it when blessing.
/// Line endings are compared as LF: a Windows checkout may have turned the
/// committed file's LFs into CRLFs.
fn check(path: &Path, actual: &str) {
    let actual = actual.replace("\r\n", "\n");
    if std::env::var_os("ALUMINIUM_BLESS").is_some() {
        std::fs::write(path, &actual).expect("write generated file");
        return;
    }
    let expected = std::fs::read_to_string(path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    if expected != actual {
        panic!(
            "{} is stale; regenerate with ALUMINIUM_BLESS=1 cargo test -p aluminium-capi --test generated\n{}",
            path.display(),
            first_difference(&expected, &actual)
        );
    }
}

/// Where two different texts first differ, for the stale-file message.
/// Finite whatever the inputs, a difference only in the final newline
/// included.
fn first_difference(expected: &str, actual: &str) -> String {
    let want: Vec<&str> = expected.split('\n').collect();
    let got: Vec<&str> = actual.split('\n').collect();
    let lines = want.len().max(got.len());
    for line in 0..lines {
        let (w, g) = (want.get(line), got.get(line));
        if w != g {
            return format!(
                "first difference, line {}:\n  committed: {:?}\n  generated: {:?}",
                line + 1,
                w.copied().unwrap_or("<end of file>"),
                g.copied().unwrap_or("<end of file>")
            );
        }
    }
    "the texts differ".into()
}

#[test]
fn a_difference_in_the_final_newline_is_reported_and_finite() {
    let message = first_difference("a\nb\n", "a\nb");
    assert!(message.contains("line 3"), "{message}");
    assert!(message.contains("<end of file>"), "{message}");
    assert!(first_difference("a", "b").contains("line 1"));
}

fn header() -> String {
    let config = cbindgen::Config::from_file(root().join("cbindgen.toml")).expect("cbindgen.toml");
    let bindings = cbindgen::Builder::new()
        .with_config(config)
        .with_src(root().join("src/lib.rs"))
        .generate()
        .expect("cbindgen generates the header");
    let mut out = Vec::new();
    bindings.write(&mut out);
    String::from_utf8(out).expect("utf-8 header")
}

#[test]
fn the_c_header_is_up_to_date() {
    check(&root().join("include/aluminium.h"), &header());
}

#[test]
fn the_js_schema_module_is_up_to_date() {
    let path = root().join("../../packages/aluminium-ts/schema.js");
    check(&path, &aluminium_capi::schema::schema_module());
}

#[test]
fn the_wire_types_are_up_to_date() {
    let path = root().join("../../packages/aluminium-ts/wire.d.ts");
    check(&path, &aluminium_capi::schema::typescript());
}

#[test]
fn the_ui_components_are_up_to_date() {
    let package = root().join("../../packages/aluminium-ts");
    check(&package.join("ui.js"), &aluminium_capi::ui::ui_module());
    check(&package.join("ui.d.ts"), &aluminium_capi::ui::ui_types());
    check(&package.join("kit.d.ts"), &aluminium_capi::ui::kit_types());
}

#[test]
fn the_react_components_are_up_to_date() {
    let package = root().join("../../packages/aluminium-react");
    check(&package.join("ui.js"), &aluminium_capi::ui::react_module());
    check(&package.join("ui.d.ts"), &aluminium_capi::ui::react_types());
}

/// The header is valid C (and C++): compile it with the system compiler
/// where there is one.
/// A directory that goes with this, also when the test fails.
struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_c_header_compiles() {
    let Some(cc) = ["cc", "clang", "gcc"].into_iter().find(|cc| {
        std::process::Command::new(cc)
            .arg("--version")
            .output()
            .is_ok()
    }) else {
        eprintln!("no C compiler found; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("aluminium-capi-header-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dir = Scratch(dir);
    let source = dir.0.join("probe.c");
    std::fs::write(
        &source,
        "#include \"aluminium.h\"\n\
         #ifdef ALUMINIUM_DEV\n\
         int main(void) { return alu_dev_new(\"{}\") == 0; }\n\
         #else\n\
         int main(void) { return alu_protocol_version() == 0; }\n\
         #endif\n",
    )
    .unwrap();
    for dev in [&[][..], &["-DALUMINIUM_DEV"]] {
        let out = std::process::Command::new(cc)
            .args(dev)
            .args(["-std=c99", "-Wall", "-Werror", "-fsyntax-only", "-I"])
            .arg(root().join("include"))
            .arg(&source)
            .output()
            .expect("run the C compiler");
        assert!(
            out.status.success(),
            "the header does not compile: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}
