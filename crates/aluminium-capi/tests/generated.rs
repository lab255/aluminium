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
        let (line, (want, got)) = expected
            .lines()
            .chain(std::iter::repeat(""))
            .zip(actual.lines().chain(std::iter::repeat("")))
            .enumerate()
            .find(|(_, (want, got))| want != got)
            .unwrap_or((0, ("", "")));
        panic!(
            "{} is stale; regenerate with ALUMINIUM_BLESS=1 cargo test -p aluminium-capi --test generated\n\
             first difference, line {}:\n  committed: {want:?}\n  generated: {got:?}",
            path.display(),
            line + 1
        );
    }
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

/// The header is valid C (and C++): compile it with the system compiler
/// where there is one.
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
    let source = dir.join("probe.c");
    std::fs::write(
        &source,
        "#include \"aluminium.h\"\nint main(void) { return alu_protocol_version() == 0; }\n",
    )
    .unwrap();
    let out = std::process::Command::new(cc)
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
