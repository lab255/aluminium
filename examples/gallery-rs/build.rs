//! Embeds `app.manifest` in the Windows (MSVC) binary. Without its
//! `supportedOS` entries Windows treats the executable as Vista/7, and
//! layered child windows (surface opacity) fail. comctl32 v6 and
//! PerMonitorV2 awareness are set by the backend itself.

fn main() {
    println!("cargo:rerun-if-changed=app.manifest");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
    {
        let dir = std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets it");
        let manifest = std::path::Path::new(&dir).join("app.manifest");
        println!("cargo:rustc-link-arg-bins=/MANIFEST:EMBED");
        println!(
            "cargo:rustc-link-arg-bins=/MANIFESTINPUT:{}",
            manifest.display()
        );
    }
}
