//! The Windows binary embeds `app.manifest` (see `build.rs`): its
//! Windows 10 `supportedOS` id is in the executable's bytes.

#[cfg(all(windows, target_env = "msvc"))]
#[test]
fn the_binary_embeds_the_windows_manifest() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_showcase-notes")).expect("the built binary");
    let id = b"8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a";
    assert!(
        exe.windows(id.len()).any(|w| w == id),
        "showcase-notes.exe has no embedded manifest with the Windows 10 supportedOS id"
    );
}
