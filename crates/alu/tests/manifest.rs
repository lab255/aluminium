//! alu.exe carries the Windows 8+ application manifest (see build.rs).

const SUPPORTED_OS: [&str; 3] = [
    "{4a2f28e3-53b9-4441-ba9c-d69d4a4a6e38}", // Windows 8
    "{1f676c76-80e1-4239-95bb-83d0f6d0da78}", // Windows 8.1
    "{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}", // Windows 10 and 11
];

#[test]
fn the_manifest_declares_windows_8_and_later() {
    let manifest = include_str!("../alu.manifest");
    for id in SUPPORTED_OS {
        assert!(
            manifest.contains(&format!("<supportedOS Id=\"{id}\"/>")),
            "alu.manifest lacks supportedOS {id}"
        );
    }
}

/// The linker stores an embedded manifest as plain XML in the RT_MANIFEST
/// resource, so the GUIDs appear verbatim in the executable.
#[cfg(all(windows, target_env = "msvc"))]
#[test]
fn the_executable_embeds_the_manifest() {
    let exe = std::fs::read(env!("CARGO_BIN_EXE_alu")).expect("read alu.exe");
    for id in SUPPORTED_OS {
        assert!(
            exe.windows(id.len()).any(|w| w == id.as_bytes()),
            "alu.exe does not embed supportedOS {id}"
        );
    }
}
