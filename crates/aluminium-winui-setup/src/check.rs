//! Whether this program can start WinUI, asked before anything of the app
//! or of WinUI runs.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::pin::{self, Arch, ENGLISH, LIST, MANIFEST};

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
    /// The folder has the runtime of another version of the Windows App SDK.
    Version {
        /// The folder.
        folder: PathBuf,
        /// Its version, by the list the stage wrote.
        found: String,
        /// The pin's.
        expected: &'static str,
    },
    /// The files are there, and the program's manifest does not name their
    /// classes: Windows would not find them.
    NoManifest(PathBuf),
}

impl Unusable {
    /// What is wrong, without what to do about it: for a host that has a
    /// command of its own for that.
    pub fn reason(&self) -> String {
        match self {
            Self::NotWindows => "WinUI runs on Windows only".into(),
            Self::Processor(name) => {
                format!("there is no WinUI runtime for this processor ({name})")
            }
            Self::NoFolder(why) => format!("the program's folder is not known: {why}"),
            Self::Missing(file) => format!(
                "the WinUI runtime is not complete: {} is missing",
                file.display()
            ),
            Self::Other {
                file,
                size,
                expected,
            } => format!(
                "the WinUI runtime is not the one this program was built for: {} has {size} \
                 bytes, not {expected}",
                file.display()
            ),
            Self::Version {
                folder,
                found,
                expected,
            } => format!(
                "{} has the WinUI runtime {found}, and this program was built for {expected}",
                folder.display()
            ),
            Self::NoManifest(program) => format!(
                "the manifest of {} does not name WinUI's classes",
                program.display()
            ),
        }
    }
}

impl fmt::Display for Unusable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason())?;
        match self {
            Self::NotWindows | Self::Processor(_) | Self::NoFolder(_) => Ok(()),
            _ => f.write_str(
                ". Build the app with aluminium-winui-setup, or run `alu winui stage`, \
                 and ship every file it puts beside the program (docs/WINUI.md)",
            ),
        }
    }
}

impl std::error::Error for Unusable {}

/// Whether the runtime of the pin is beside this program, and whether its
/// manifest names WinUI's application class.
///
/// It looks at names and sizes: every DLL, `resources.pri` and the other
/// files XAML reads, and WinUI's texts in English and in every language that
/// `winui-files.txt`, the list the stage wrote, has. It asks Windows for one
/// class of the manifest. So it finds a file that was not shipped, was cut
/// short or is of another version. It does **not** find a file of the right
/// size with wrong bytes, or a manifest that names other classes wrongly,
/// and it is no promise that WinUI starts. The licences are not looked at.
///
/// Cheap: it loads no DLL and starts nothing, and reads one short list.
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

/// Whether the runtime of the pin is in `folder`, staged for a host
/// (`Setup::for_host`): for a library that is loaded into a program of
/// someone else's, whose own folder and manifest say nothing. What it looks
/// at and what not is as for [`check`]; of the manifest it sees only that it
/// is there.
///
/// # Errors
///
/// The first thing that is wrong, with the file's name.
pub fn check_folder(folder: &Path, arch: Arch) -> Result<(), Unusable> {
    check_files(folder, arch)?;
    let manifest = folder.join(MANIFEST);
    match manifest.is_file() {
        true => Ok(()),
        false => Err(Unusable::Missing(manifest)),
    }
}

/// The version in the first line of a list, `… Windows App SDK 2.7.2 for …`.
fn version_in(list: &str) -> Option<&str> {
    let first = list.lines().next()?.strip_prefix('#')?;
    first.split_once("Windows App SDK ")?.1.split(' ').next()
}

fn check_files(folder: &Path, arch: Arch) -> Result<(), Unusable> {
    let size = |file: &Path| match std::fs::metadata(file) {
        Ok(found) if found.is_file() => Ok(found.len()),
        _ => Err(Unusable::Missing(file.to_path_buf())),
    };
    let list = folder.join(LIST);
    let staged = std::fs::read_to_string(&list).map_err(|_| Unusable::Missing(list))?;
    if let Some(found) = version_in(&staged).filter(|v| *v != pin::version()) {
        return Err(Unusable::Version {
            folder: folder.to_path_buf(),
            found: found.into(),
            expected: pin::version(),
        });
    }
    let is_staged = |path: &str| staged.lines().any(|line| line == path);
    for expected in pin::files(arch).filter(|f| !f.is_notice()) {
        let needed = expected.language().is_none_or(|l| l == ENGLISH);
        if !needed && !is_staged(expected.path) {
            continue;
        }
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
    Ok(())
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

    /// English and German alone, as `alu winui stage --languages de-DE`.
    fn staged(arch: Arch) -> impl Iterator<Item = pin::File> {
        pin::files(arch).filter(|f| f.language().is_none_or(|l| [ENGLISH, "de-DE"].contains(&l)))
    }

    fn runtime(arch: Arch) -> Scratch {
        let folder = Scratch::new();
        let mut list = String::new();
        for file in staged(arch) {
            let path = folder.join(file.path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            // Sparse: the size is all that counts.
            let made = std::fs::File::create(path).unwrap();
            made.set_len(file.size).unwrap();
            list += &format!("{}\n", file.path);
        }
        std::fs::write(folder.join(LIST), list).unwrap();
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
        let all = staged(Arch::X64).filter(|f| !f.is_notice());
        let all: Vec<_> = all.map(|f| f.path).chain([LIST]).collect();
        assert!(all.contains(&pin::RESOURCES));
        assert_eq!(all.iter().filter(|p| p.starts_with("de-DE/")).count(), 2);
        for path in all {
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
    fn another_version_is_named_by_its_list_and_this_one_passes() {
        let folder = runtime(Arch::X64);
        let list = std::fs::read_to_string(folder.join(LIST)).unwrap();
        let head = |version: &str| {
            let name = format!("Windows App SDK {version} for x64 (pin 0123abcd)");
            let list = format!("# Put here by aluminium-winui-setup: {name}\n{list}");
            std::fs::write(folder.join(LIST), list).unwrap();
            check_files(&folder, Arch::X64)
        };
        assert_eq!(head(pin::version()), Ok(()));
        let error = head("2.7.1").unwrap_err().to_string();
        assert!(error.contains("runtime 2.7.1") && error.contains(pin::version()));
    }

    #[test]
    fn a_folder_for_a_host_needs_its_manifest_too() {
        let folder = runtime(Arch::X64);
        let manifest = folder.join(MANIFEST);
        assert_eq!(
            check_folder(&folder, Arch::X64),
            Err(Unusable::Missing(manifest.clone()))
        );
        std::fs::write(manifest, "").unwrap();
        assert_eq!(check_folder(&folder, Arch::X64), Ok(()));
    }

    #[test]
    fn a_resource_file_of_another_size_is_refused() {
        let folder = runtime(Arch::X64);
        for size in [0, 1] {
            std::fs::write(folder.join(pin::RESOURCES), vec![0; size]).unwrap();
            let error = check_files(&folder, Arch::X64).unwrap_err();
            assert!(matches!(error, Unusable::Other { .. }), "{error}");
        }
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
