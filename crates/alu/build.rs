//! Embeds `alu.manifest` in `alu.exe` on Windows MSVC targets.
//!
//! The manifest's `supportedOS` list opts the process in to Windows 8+
//! behaviour, which layered child windows (surface opacity) need. Other
//! targets ignore it. GNU toolchains would need a resource compiler, so
//! they go without; the backend still works there, minus layered children.

fn main() {
    println!("cargo:rerun-if-changed=alu.manifest");
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if windows && msvc {
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR");
        let manifest = std::path::Path::new(&dir).join("alu.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
