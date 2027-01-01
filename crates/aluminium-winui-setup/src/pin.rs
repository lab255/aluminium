//! Which runtime, and which of its files: the lists in `pin/`.

const FILES: &str = include_str!("../pin/files.txt");
const PACKAGES: &str = include_str!("../pin/packages.txt");

/// The package with the runtime: what Microsoft installs on a computer that
/// shares it, for each processor in a package of Windows' own form.
pub(crate) const RUNTIME: &str = "Microsoft.WindowsAppSDK.Runtime";

/// XAML's styles, texts and pictures in one file. Without it XAML does not
/// start.
#[cfg(test)]
pub(crate) const RESOURCES: &str = "resources.pri";

/// The list of classes, beside the runtime's files in a package.
#[cfg(feature = "stage")]
pub(crate) const CLASSES: &str = "AppxManifest.xml";

/// WinUI's classes, for a program whose own manifest is not ours to change.
pub(crate) const MANIFEST: &str = "runtime.manifest";

/// What was staged into a folder, one path a line: what an app ships beside
/// its program. Written last, so a folder with it is whole.
pub(crate) const LIST: &str = "winui-files.txt";

/// XAML falls back to these texts.
pub(crate) const ENGLISH: &str = "en-us";

fn lines(text: &'static str) -> impl Iterator<Item = &'static str> {
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// The processor a runtime is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    /// Intel and AMD, 64 bits.
    X64,
    /// Arm, 64 bits.
    Arm64,
}

impl Arch {
    /// From Rust's name for it (`x86_64`, `aarch64`) or Microsoft's (`x64`,
    /// `arm64`). WinUI's 32-bit runtime is not supported.
    pub fn named(name: &str) -> Option<Self> {
        match name {
            "x86_64" | "x64" => Some(Self::X64),
            "aarch64" | "arm64" => Some(Self::Arm64),
            _ => None,
        }
    }

    /// This program's.
    pub fn current() -> Option<Self> {
        Self::named(std::env::consts::ARCH)
    }

    /// Microsoft's name for it.
    pub fn name(self) -> &'static str {
        match self {
            Self::X64 => "x64",
            Self::Arm64 => "arm64",
        }
    }

    fn of<T>(self, x64: T, arm64: T) -> T {
        match self {
            Self::X64 => x64,
            Self::Arm64 => arm64,
        }
    }
}

/// A file of the runtime beside a program.
#[derive(Debug, Clone, Copy)]
pub(crate) struct File {
    /// The package it is from.
    #[cfg_attr(not(feature = "stage"), allow(dead_code))]
    pub package: &'static str,
    pub size: u64,
    /// With `/` between folders.
    pub path: &'static str,
}

impl File {
    /// The language of WinUI's own texts, as Microsoft writes it, when it is
    /// a file of those.
    pub fn language(&self) -> Option<&'static str> {
        let (language, _) = self.path.split_once('/')?;
        self.path.ends_with(".mui").then_some(language)
    }

    /// A licence or a notice: shipped, and no program reads it.
    pub fn is_notice(&self) -> bool {
        self.path.ends_with(".txt")
    }
}

pub(crate) fn files(arch: Arch) -> impl Iterator<Item = File> {
    lines(FILES).map(move |line| {
        let words: Vec<&str> = line.splitn(4, ' ').collect();
        let [package, x64, arm64, path] = words[..] else {
            panic!("pin/files.txt: four words a line, not {line:?}");
        };
        let size = arch.of(x64, arm64);
        File {
            package,
            size: size.parse().expect("pin/files.txt: a size"),
            path,
        }
    })
}

/// The version of the Windows App SDK.
pub fn version() -> &'static str {
    let runtime = lines(PACKAGES).find_map(|l| l.strip_prefix(RUNTIME));
    let version = runtime.and_then(|rest| rest.split(' ').nth(1));
    version.expect("pin/packages.txt has the runtime")
}

#[cfg(feature = "stage")]
pub use of_packages::*;

#[cfg(feature = "stage")]
mod of_packages {
    use super::{files, lines, version, Arch, File, PACKAGES, RUNTIME};

    const HASHES: &str = include_str!("../pin/sha256.txt");

    /// A package on nuget.org.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Package {
        /// Its name.
        pub name: &'static str,
        /// Its exact version.
        pub version: &'static str,
        /// The size of the `.nupkg`.
        pub bytes: u64,
        /// The SHA-512 of the `.nupkg`, in hex.
        pub sha512: &'static str,
        /// The SHA-256 of its lists of classes, if it has them: for x64 and
        /// for arm64.
        pub(crate) classes: Option<[&'static str; 2]>,
    }

    impl Package {
        /// Where its licence can be read.
        pub fn licence(&self) -> String {
            format!(
                "https://www.nuget.org/packages/{}/{}/License",
                self.name, self.version
            )
        }

        /// Where the package has one of Windows' own form with the files for
        /// `arch`, if it does.
        pub(crate) fn inner(&self, arch: Arch) -> Option<String> {
            let line = self.version.split('.').next()?;
            (self.name == RUNTIME).then(|| {
                let arch = arch.name();
                format!("tools/MSIX/win10-{arch}/Microsoft.WindowsAppRuntime.{line}.msix")
            })
        }

        /// The SHA-256 of its list of classes for `arch`.
        pub(crate) fn classes(&self, arch: Arch) -> Option<&'static str> {
            self.classes.map(|[x64, arm64]| arch.of(x64, arm64))
        }
    }

    /// The packages of the pin.
    pub fn packages() -> impl Iterator<Item = Package> {
        lines(PACKAGES).map(|line| {
            let mut words = line.split(' ');
            let mut word = || words.next().expect("pin/packages.txt: six words a line");
            Package {
                name: word(),
                version: word(),
                bytes: word().parse().expect("pin/packages.txt: a size"),
                sha512: word(),
                classes: Some([word(), word()]).filter(|w| *w != ["-"; 2]),
            }
        })
    }

    /// All that staging goes by, for one processor.
    #[derive(Debug, Clone)]
    pub(crate) struct Pin {
        /// Another for every other set of files: two versions of Aluminium
        /// may have one version of the SDK.
        pub name: String,
        pub arch: Arch,
        pub packages: Vec<Package>,
        /// Each with its SHA-256, in hex.
        pub files: Vec<(File, &'static str)>,
    }

    impl Pin {
        pub fn of(arch: Arch) -> Self {
            let hashes = lines(HASHES).map(|line| {
                let words: Vec<&str> = line.splitn(3, ' ').collect();
                let [x64, arm64, path] = words[..] else {
                    panic!("pin/sha256.txt: three words a line, not {line:?}");
                };
                (path, arch.of(x64, arm64))
            });
            let files = files(arch).zip(hashes).map(|(file, (path, hash))| {
                assert_eq!(file.path, path, "pin/: the lists have one order");
                (file, hash)
            });
            let files: Vec<_> = files.collect();
            let all: String = files
                .iter()
                .map(|(f, h)| format!("{} {h}\n", f.path))
                .collect();
            Self {
                name: format!(
                    "Windows App SDK {} for {} (pin {})",
                    version(),
                    arch.name(),
                    &crate::fetch::sha256_of(all.as_bytes())[..8]
                ),
                arch,
                packages: packages().collect(),
                files,
            }
        }

        /// WinUI's languages, as Microsoft writes them.
        pub fn languages(&self) -> Vec<&'static str> {
            let mut all: Vec<_> = self
                .files
                .iter()
                .filter_map(|(f, _)| f.language())
                .collect();
            all.sort_unstable();
            all.dedup();
            all
        }
    }
}

#[cfg(all(test, feature = "stage"))]
mod tests {
    use super::*;

    #[test]
    fn the_lists_agree_and_name_no_file_twice() {
        for arch in [Arch::X64, Arch::Arm64] {
            let pin = Pin::of(arch);
            assert_eq!(pin.files.len(), files(arch).count());
            assert!(pin.files.iter().any(|(f, _)| f.path == RESOURCES));
            let mut names: Vec<_> = pin
                .files
                .iter()
                .map(|(f, _)| f.path.to_lowercase())
                .collect();
            names.sort();
            names.dedup();
            assert_eq!(names.len(), pin.files.len());
            for (file, hash) in &pin.files {
                assert!(hash.len() == 64 && file.size > 0, "{file:?}");
                let known = pin.packages.iter().any(|p| p.name == file.package);
                assert!(known, "{file:?}");
            }
            assert!(pin.languages().len() > 80 && pin.languages().contains(&ENGLISH));
        }
    }
}
