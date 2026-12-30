//! Which runtime, and which of its files: the lists in `pin/`.

#[cfg(feature = "stage")]
const PACKAGES: &str = include_str!("../pin/packages.txt");
const FILES: &str = include_str!("../pin/files.txt");

/// XAML's styles, texts and pictures in one file, made while staging.
/// Without it XAML does not start.
pub(crate) const RESOURCES: &str = "resources.pri";

fn lines(text: &'static str) -> impl Iterator<Item = &'static str> {
    text.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
}

/// A package on nuget.org.
#[cfg(feature = "stage")]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Package {
    /// Its name.
    pub name: &'static str,
    /// Its exact version.
    pub version: &'static str,
    /// The SHA-512 of the `.nupkg`, in hex.
    pub sha512: &'static str,
}

/// The packages of the pin.
#[cfg(feature = "stage")]
pub fn packages() -> impl Iterator<Item = Package> {
    lines(PACKAGES).map(|line| {
        let mut words = line.split(' ');
        let mut word = || words.next().expect("pin/packages.txt: three words a line");
        Package {
            name: word(),
            version: word(),
            sha512: word(),
        }
    })
}

/// The version of the Windows App SDK.
#[cfg(feature = "stage")]
pub fn version() -> &'static str {
    let winui = packages().find(|p| p.name == "Microsoft.WindowsAppSDK.WinUI");
    winui.expect("pin/packages.txt has WinUI").version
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
}

/// A file every program needs beside it.
pub(crate) struct File {
    #[cfg(feature = "stage")]
    pub package: &'static str,
    pub size: u64,
    /// With `/` between folders.
    pub path: &'static str,
}

pub(crate) fn files(arch: Arch) -> impl Iterator<Item = File> {
    lines(FILES).map(move |line| {
        let words: Vec<&str> = line.splitn(4, ' ').collect();
        let [_package, x64, arm64, path] = words[..] else {
            panic!("pin/files.txt: four words a line, not {line:?}");
        };
        let size = match arch {
            Arch::X64 => x64,
            Arch::Arm64 => arm64,
        };
        File {
            #[cfg(feature = "stage")]
            package: _package,
            size: size.parse().expect("pin/files.txt: a size"),
            path,
        }
    })
}
