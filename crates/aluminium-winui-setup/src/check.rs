//! Whether this program can start WinUI, asked before anything of the app
//! or of WinUI runs.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::pin::{self, Arch, RESOURCES};

/// Why this program cannot use WinUI.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Unusable {
    /// WinUI is Microsoft's, for Windows only.
    NotWindows,
    /// There is no runtime for this processor.
    Processor(&'static str),
    /// The program's own folder cannot be found.
    NoFolder(String),
    /// A file of the runtime is not beside the program.
    Missing(PathBuf),
    /// A file is there and is not the pin's: of another version, of another
    /// processor, or cut short.
    Other {
        /// The file.
        file: PathBuf,
        /// Its size in bytes.
        size: u64,
        /// The size of the pin's file.
        expected: u64,
    },
    /// The files are there, and the program's manifest does not name their
    /// classes: Windows would not find them.
    NoManifest(PathBuf),
}

impl fmt::Display for Unusable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const STEP: &str = "Build the app with aluminium-winui-setup, or run `alu winui stage`, \
                            and ship every file it puts beside the program (docs/WINUI.md)";
        match self {
            Self::NotWindows => write!(f, "WinUI runs on Windows only"),
            Self::Processor(name) => {
                write!(f, "there is no WinUI runtime for this processor ({name})")
            }
            Self::NoFolder(why) => write!(f, "the program's folder is not known: {why}"),
            Self::Missing(file) => write!(
                f,
                "the WinUI runtime is not complete: {} is missing. {STEP}",
                file.display()
            ),
            Self::Other {
                file,
                size,
                expected,
            } => write!(
                f,
                "the WinUI runtime is not the one this program was built for: {} has {size} \
                 bytes, not {expected}. {STEP}",
                file.display()
            ),
            Self::NoManifest(program) => write!(
                f,
                "the manifest of {} does not name WinUI's classes. {STEP}",
                program.display()
            ),
        }
    }
}

impl std::error::Error for Unusable {}

/// Whether the runtime of the pin is beside this program and its manifest
/// names the runtime's classes.
///
/// Cheap: it asks for the size of some thirty files and looks up one name.
/// It reads no file, loads no DLL and starts nothing. So it does not find a
/// file of the right size with wrong bytes, nor does it say that WinUI will
/// start.
///
/// # Errors
///
/// The first thing that is wrong, with the file's name.
pub fn check() -> Result<(), Unusable> {
    if cfg!(not(target_os = "windows")) {
        return Err(Unusable::NotWindows);
    }
    let arch = Arch::current().ok_or(Unusable::Processor(std::env::consts::ARCH))?;
    let program = std::env::current_exe().map_err(|e| Unusable::NoFolder(e.to_string()))?;
    let folder = program
        .parent()
        .ok_or_else(|| Unusable::NoFolder(program.display().to_string()))?;
    check_files(folder, arch)?;
    if !manifest_names("Microsoft.UI.Xaml.Application") {
        return Err(Unusable::NoManifest(program));
    }
    Ok(())
}

fn check_files(folder: &Path, arch: Arch) -> Result<(), Unusable> {
    let size = |file: &Path| match std::fs::metadata(file) {
        Ok(found) if found.is_file() => Ok(found.len()),
        _ => Err(Unusable::Missing(file.to_path_buf())),
    };
    for expected in pin::files(arch) {
        let file = folder.join(expected.path);
        let size = size(&file)?;
        if size != expected.size {
            return Err(Unusable::Other {
                file,
                size,
                expected: expected.size,
            });
        }
    }
    // Made while staging, so its size is not the pin's to say.
    let resources = folder.join(RESOURCES);
    match size(&resources)? {
        0 => Err(Unusable::Missing(resources)),
        _ => Ok(()),
    }
}

/// Whether the activation context, which Windows makes from the program's
/// manifest, has the WinRT class `name`.
#[cfg(target_os = "windows")]
fn manifest_names(name: &str) -> bool {
    use std::ffi::c_void;

    /// `ACTCTX_SECTION_KEYED_DATA`.
    #[repr(C)]
    struct Found {
        size: u32,
        format: u32,
        data: *const c_void,
        length: u32,
        global: *const c_void,
        global_length: u32,
        base: *const c_void,
        total_length: u32,
        context: *const c_void,
        roster: u32,
        flags: u32,
        // `AssemblyMetadata`.
        information: *const c_void,
        metadata_base: *const c_void,
        metadata_length: u32,
        metadata_global: *const c_void,
        metadata_global_length: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn FindActCtxSectionStringW(
            flags: u32,
            extension: *const c_void,
            section: u32,
            string: *const u16,
            found: *mut Found,
        ) -> i32;
    }

    /// `ACTIVATION_CONTEXT_SECTION_WINRT_ACTIVATABLE_CLASSES`.
    const CLASSES: u32 = 12;
    let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
    // SAFETY: all fields are integers or pointers, for which zero is valid.
    let mut found: Found = unsafe { std::mem::zeroed() };
    found.size = size_of::<Found>() as u32;
    // SAFETY: the name ends in a zero and `found` says its own size. No
    // flag: no handle comes back that would have to be released.
    unsafe {
        FindActCtxSectionStringW(0, std::ptr::null(), CLASSES, name.as_ptr(), &mut found) != 0
    }
}

#[cfg(not(target_os = "windows"))]
fn manifest_names(_: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    fn runtime(arch: Arch) -> Scratch {
        let folder = Scratch::new();
        for file in pin::files(arch) {
            let path = folder.join(file.path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            // Sparse: the size is all that counts.
            let made = std::fs::File::create(path).unwrap();
            made.set_len(file.size).unwrap();
        }
        std::fs::write(folder.join(RESOURCES), "made").unwrap();
        folder
    }

    #[test]
    fn a_whole_runtime_passes() {
        for arch in [Arch::X64, Arch::Arm64] {
            assert_eq!(check_files(&runtime(arch), arch), Ok(()));
        }
    }

    #[test]
    fn every_file_that_is_missing_is_named() {
        let folder = runtime(Arch::X64);
        let all = pin::files(Arch::X64).map(|f| f.path);
        for path in all.chain([RESOURCES]) {
            let file = folder.join(path);
            let aside = folder.join("aside");
            std::fs::rename(&file, &aside).unwrap();
            let error = check_files(&folder, Arch::X64).unwrap_err();
            assert_eq!(error, Unusable::Missing(file.clone()));
            assert!(error.to_string().contains(&file.display().to_string()));
            std::fs::rename(&aside, &file).unwrap();
        }
        assert_eq!(check_files(&folder, Arch::X64), Ok(()));
    }

    #[test]
    fn the_runtime_of_another_processor_or_version_is_refused() {
        let error = check_files(&runtime(Arch::Arm64), Arch::X64).unwrap_err();
        assert!(matches!(error, Unusable::Other { .. }), "{error}");
        assert!(error
            .to_string()
            .contains("not the one this program was built for"));
    }

    #[test]
    fn an_empty_resource_file_is_as_good_as_none() {
        let folder = runtime(Arch::X64);
        std::fs::write(folder.join(RESOURCES), "").unwrap();
        let error = check_files(&folder, Arch::X64).unwrap_err();
        assert_eq!(error, Unusable::Missing(folder.join(RESOURCES)));
    }

    #[test]
    #[cfg(not(target_os = "windows"))]
    fn elsewhere_the_answer_is_windows_only() {
        assert_eq!(check(), Err(Unusable::NotWindows));
    }

    /// The test program has no runtime beside it and no manifest of ours.
    #[test]
    #[cfg(target_os = "windows")]
    fn a_program_without_the_runtime_or_its_manifest_is_told() {
        assert!(matches!(check(), Err(Unusable::Missing(_))));
        assert!(!manifest_names("Microsoft.UI.Xaml.Application"));
    }
}
