//! What an app asks for, and what can go wrong.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::fetch::Source;
use crate::pin::{self, Arch};
use crate::stage::{visual_cpp_note, Staged};

/// The result of staging.
pub type Result<T> = std::result::Result<T, Error>;

/// The languages of WinUI's own texts, such as those a screen reader says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Languages {
    /// All that Microsoft has (86).
    #[default]
    All,
    /// These, by names such as `de-DE`, and English, which WinUI falls back
    /// to. Saves 3.5 MB with English alone.
    Only(Vec<String>),
}

/// The WinUI runtime an app wants beside its program.
#[derive(Debug, Clone, Default)]
pub struct Setup {
    pub(crate) licence: bool,
    pub(crate) languages: Languages,
    pub(crate) manifest: Option<PathBuf>,
    pub(crate) resources: Option<PathBuf>,
    pub(crate) cache: Option<PathBuf>,
    pub(crate) program: Option<PathBuf>,
    folder: Option<PathBuf>,
}

/// The environment variable for [`Setup::cache`].
const CACHE: &str = "ALUMINIUM_WINUI_CACHE";

impl Setup {
    /// The runtime of the pin with all its languages. The cache is the
    /// folder in `ALUMINIUM_WINUI_CACHE`, or one of the user's.
    pub fn new() -> Self {
        Self {
            cache: std::env::var_os(CACHE)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            ..Self::default()
        }
    }

    /// Say that you have read Microsoft's licence and that your app keeps
    /// its terms: nothing is fetched before. `docs/WINUI.md` names the
    /// duties; this call does not discharge them.
    pub fn accept_microsoft_licence(mut self) -> Self {
        self.licence = true;
        self
    }

    /// Which languages WinUI's own texts come in, for [`stage`](Self::stage)
    /// into a folder of the app's own. [`run`](Self::run) always puts all of
    /// them beside the program: the apps of a workspace share that folder,
    /// and one must not take away what another wants.
    pub fn languages(mut self, languages: Languages) -> Self {
        self.languages = languages;
        self
    }

    /// The app's own manifest, which WinUI's part is added to: a program has
    /// one. Its settings stay. Where it says nothing of them, Windows 10,
    /// the common controls version 6 and scaling for each monitor are added.
    pub fn manifest(mut self, file: impl Into<PathBuf>) -> Self {
        self.manifest = Some(file.into());
        self
    }

    /// Use this `resources.pri` instead of making one, for a build that is
    /// not on Windows. It has to be the one that a stage of the same version
    /// of this crate makes, the same for every app and both processors; any
    /// other is refused.
    pub fn resources(mut self, file: impl Into<PathBuf>) -> Self {
        self.resources = Some(file.into());
        self
    }

    /// Also put a copy of this program into the folder of
    /// [`stage`](Self::stage), with the runtime's classes in its manifest:
    /// the one the program has, or, when it has none, that of
    /// [`manifest`](Self::manifest). Sign the copy, not the program. On
    /// Windows only.
    ///
    /// Programs staged there earlier stay.
    pub fn program(mut self, file: impl Into<PathBuf>) -> Self {
        self.program = Some(file.into());
        self
    }

    /// Where the packages are kept, unpacked: about 270 MB. What is staged
    /// from there is checked each time.
    pub fn cache(mut self, folder: impl Into<PathBuf>) -> Self {
        self.cache = Some(folder.into());
        self
    }

    /// Where the package's programs are built, for [`run`](Self::run).
    /// Needed only where cargo keeps what build scripts make apart from
    /// them (`build.build-dir`): it does not tell a script the folder.
    pub fn programs(mut self, folder: impl Into<PathBuf>) -> Self {
        self.folder = Some(folder.into());
        self
    }

    /// For `build.rs`: put the runtime, in all its languages, beside the
    /// package's programs and embed the merged manifest in them. Cargo runs
    /// the script again when a file of it is missing or was changed. On an
    /// error it ends the build with a message that says what to do.
    ///
    /// The files are not cargo's: `cargo clean -p` leaves them, a whole
    /// `cargo clean` does not.
    pub fn run(&self) {
        if let Err(error) = self.try_run() {
            println!("cargo::error={error}");
            std::process::exit(1);
        }
    }

    /// [`run`](Self::run), with the error for the caller. `None` when the
    /// build is not for Windows, or only for docs.rs.
    ///
    /// # Errors
    ///
    /// See [`Error`].
    pub fn try_run(&self) -> Result<Option<Staged>> {
        let var = |name: &str| std::env::var(name).unwrap_or_default();
        if self.languages != Languages::All || self.program.is_some() {
            return Err(Error::OwnFolderOnly);
        }
        print!("{}", self.watched());
        if var("CARGO_CFG_TARGET_OS") != "windows" || !var("DOCS_RS").is_empty() {
            return Ok(None);
        }
        if var("CARGO_CFG_TARGET_ENV") != "msvc" {
            return Err(Error::Target(format!(
                "{}: build for one that ends in -msvc, whose linker embeds a manifest",
                var("TARGET")
            )));
        }
        let arch = Arch::named(&var("CARGO_CFG_TARGET_ARCH")).ok_or_else(|| {
            Error::Target(format!(
                "{}: there is a runtime for x86_64 and aarch64",
                var("TARGET")
            ))
        })?;
        let out = PathBuf::from(var("OUT_DIR"));
        let folder = match &self.folder {
            Some(folder) => folder,
            None => programs(&out).ok_or_else(|| {
                Error::Target(format!(
                    "{}: name the programs' folder with .programs()",
                    out.display()
                ))
            })?,
        };
        let (staged, merged) = self.stage_for_build(folder, arch)?;
        for path in &staged.paths {
            println!("cargo::rerun-if-changed={}", folder.join(path).display());
        }
        for note in &staged.notes {
            println!("cargo::warning={note}");
        }
        let manifest = out.join("winui.manifest");
        std::fs::write(&manifest, merged).map_err(|error| Error::File(manifest.clone(), error))?;
        println!("cargo::rustc-link-arg-bins=/MANIFEST:EMBED");
        // The linker adds an execution level of its own otherwise, beside
        // the one the app's manifest may ask for.
        println!("cargo::rustc-link-arg-bins=/MANIFESTUAC:NO");
        println!(
            "cargo::rustc-link-arg-bins=/MANIFESTINPUT:{}",
            manifest.display()
        );
        let features = var("CARGO_CFG_TARGET_FEATURE");
        if !features.split(',').any(|f| f == "crt-static") {
            println!("cargo::warning={}", visual_cpp_note("VCRUNTIME140.dll"));
        }
        Ok(Some(staged))
    }

    /// What cargo runs the script again for, whatever comes of this run.
    fn watched(&self) -> String {
        let files = [&self.manifest, &self.resources].into_iter().flatten();
        let files = files.map(|file| format!("cargo::rerun-if-changed={}\n", file.display()));
        format!(
            "cargo::rerun-if-changed=build.rs\ncargo::rerun-if-env-changed={CACHE}\n\
             cargo::rerun-if-env-changed=DOCS_RS\n{}",
            files.collect::<String>()
        )
    }

    /// Make the `resources.pri` of these parts, by name, on Windows. For the
    /// tool that writes the pin. A folder in `work` is used and deleted.
    ///
    /// # Errors
    ///
    /// When there is no `makepri.exe`, or it fails.
    pub fn merged_resources(parts: &[(&str, &[u8])], work: &Path) -> Result<Vec<u8>> {
        crate::resources::merge(&crate::resources::makepri()?, parts, work)
    }

    /// Fetch a package of the pin into `folder`, where it is unpacked as
    /// `package`. For a tool that reads what staging does not.
    ///
    /// # Errors
    ///
    /// When it cannot be fetched, and before the licence is accepted.
    pub fn unpack(&self, package: &pin::Package, folder: &Path) -> Result<()> {
        if !self.licence {
            return Err(Error::Licence);
        }
        Source::nuget(self.cache.clone())?.unpack(package, folder)
    }
}

/// Where cargo puts the programs of the build whose `OUT_DIR` is `out`:
/// beside the folder `build`. In that is `<package>-<hash>/out`, or in newer
/// versions of cargo `<package>/<hash>/out`. Cargo has no variable for it.
fn programs(out: &Path) -> Option<&Path> {
    let mut above = out.ancestors().skip(2);
    above.find(|folder| folder.ends_with("build"))?.parent()
}

/// Why the runtime could not be staged.
#[non_exhaustive]
pub enum Error {
    /// [`Setup::accept_microsoft_licence`] was not called.
    Licence,
    /// The build is for something there is no runtime for.
    Target(String),
    /// There is no folder of the user's to keep the packages in.
    NoCache,
    /// A program of the system is missing: `curl`, `tar` or `unzip`.
    NoTool(&'static str),
    /// A package could not be downloaded.
    Download {
        /// Its address.
        url: String,
        /// What `curl` said.
        why: String,
        /// Where a package file from elsewhere is taken from.
        by_hand: PathBuf,
    },
    /// A package is not the one of the pin.
    Hash {
        /// Its address or file.
        from: String,
        /// Its SHA-512.
        found: String,
        /// The pin's.
        expected: String,
    },
    /// A package could not be unpacked, and why.
    Unpack(PathBuf, String),
    /// A file is not the pin's, though its package was just fetched.
    Changed(PathBuf),
    /// This `resources.pri`, given or made, is not the pin's: what it is
    /// from, its size and SHA-256.
    Resources(PathBuf, usize, String),
    /// `makepri.exe` is not in these folders, where the Windows SDK has it.
    NoWindowsSdk(Vec<PathBuf>),
    /// `resources.pri` is made on Windows only.
    ResourcesNeedWindows,
    /// `makepri.exe` failed, and what it said.
    Makepri(String),
    /// WinUI has no texts in this language; those it has.
    Language(String, Vec<String>),
    /// The app's manifest cannot be added to, and why.
    Manifest(PathBuf, String),
    /// The program cannot be staged, and why.
    Program(PathBuf, String),
    /// A program's manifest is changed on Windows only.
    ProgramNeedsWindows,
    /// [`Setup::languages`] and [`Setup::program`] are for a folder of the
    /// app's own.
    OwnFolderOnly,
    /// A file the runtime needs to put there is there, and no stage of ours
    /// put it there.
    Occupied(PathBuf),
    /// A file cannot be replaced or deleted while programs use it.
    InUse {
        /// The file.
        file: PathBuf,
        /// The programs, as Windows names them. Empty if it does not say.
        by: Vec<String>,
    },
    /// A file could not be read or written.
    File(PathBuf, io::Error),
}

impl fmt::Display for Error {
    /// One line: cargo shows no more of a build script's error.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Licence => write!(
                f,
                "the WinUI runtime is Microsoft's, and an app that ships it has duties under \
                 Microsoft's licence: https://www.nuget.org/packages/Microsoft.WindowsAppSDK.WinUI/{}/License \
                 (docs/WINUI.md names them). Accept it with .accept_microsoft_licence() in \
                 build.rs, or --accept-microsoft-licence on alu's command line",
                pin::version()
            ),
            Self::Target(why) => write!(f, "WinUI: this target is not supported: {why}"),
            Self::NoCache => write!(
                f,
                "there is no folder for the WinUI packages: set {CACHE} to one"
            ),
            Self::NoTool(name) => write!(
                f,
                "{name} is not installed, which fetching the WinUI runtime needs"
            ),
            Self::Download { url, why, by_hand } => write!(
                f,
                "cannot download the WinUI runtime from {url} ({why}). Connect this computer to \
                 the network, or put that file at {}",
                by_hand.display()
            ),
            Self::Hash {
                from,
                found,
                expected,
            } => write!(
                f,
                "{from} is not the package this version of Aluminium was tested with, and is not \
                 used: its SHA-512 is {found}, not {expected}"
            ),
            Self::Unpack(file, why) => write!(f, "cannot unpack {}: {why}", file.display()),
            Self::Changed(file) => write!(
                f,
                "{} is not the file this version of Aluminium was tested with, though its package \
                 was just fetched: something on this computer changes or removes it",
                file.display()
            ),
            Self::Resources(from, size, hash) => write!(
                f,
                "the resources.pri of {} is not the one this version of Aluminium was tested \
                 with, and is not used: it has {size} bytes and the SHA-256 {hash}. Name the right \
                 one, from a stage of this version, with .resources()",
                from.display()
            ),
            Self::NoWindowsSdk(searched) => {
                let searched: Vec<_> = searched.iter().map(|p| p.display().to_string()).collect();
                write!(
                    f,
                    "resources.pri needs makepri.exe of the Windows SDK, which is not in {}: \
                     install the Windows 11 SDK with Visual Studio's installer",
                    searched.join(" or ")
                )
            }
            Self::ResourcesNeedWindows => write!(
                f,
                "resources.pri, without which WinUI does not start, is made by a tool that runs \
                 on Windows only: build there, or name one that was made there with .resources()"
            ),
            Self::Makepri(why) => write!(f, "makepri.exe could not make resources.pri: {why}"),
            Self::Language(name, known) => write!(
                f,
                "WinUI has no texts in {name:?}. It has {}",
                known.join(", ")
            ),
            Self::Manifest(file, why) => write!(
                f,
                "WinUI's classes cannot be added to {}: {why}",
                file.display()
            ),
            Self::Program(file, why) => write!(f, "{} cannot be staged: {why}", file.display()),
            Self::ProgramNeedsWindows => {
                write!(f, "WinUI's classes can be added to a program on Windows only")
            }
            Self::OwnFolderOnly => write!(
                f,
                "build.rs stages the whole runtime, in all languages, into a folder that every app \
                 of the workspace shares: choose .languages() or a .program() for a folder of the \
                 app's own, with .stage() or `alu winui stage`"
            ),
            Self::Occupied(file) => write!(
                f,
                "{} is in the way of the WinUI runtime, and no earlier stage put it there: it is \
                 left as it is. Move it, or stage into another folder",
                file.display()
            ),
            Self::InUse { file, by } => {
                let by = match &by[..] {
                    [] => "a program that runs from that folder".to_string(),
                    names => names.join(", "),
                };
                write!(
                    f,
                    "{} is in use: close {by} and do this again",
                    file.display()
                )
            }
            Self::File(file, error) => write!(f, "{}: {error}", file.display()),
        }
    }
}

/// As [`Display`](fmt::Display), for a `main` that returns the error.
impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::File(_, error) => Some(error),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_programs_are_beside_cargos_build_folder() {
        for out in [
            "/a/target/debug/build/app-0123/out",
            "/a/target/debug/build/app/0123/out",
        ] {
            assert_eq!(programs(Path::new(out)), Some(Path::new("/a/target/debug")));
        }
        assert_eq!(programs(Path::new("/elsewhere/app/out")), None);
        assert_eq!(programs(Path::new("")), None);
    }

    /// The first thing an app that forgot it meets, before any download.
    #[test]
    fn nothing_happens_before_the_licence_is_accepted() {
        let folder = crate::scratch::Scratch::new();
        let setup = Setup::new().cache(folder.join("cache"));
        let error = setup.stage(&folder.join("stage"), Arch::X64).unwrap_err();
        assert!(matches!(error, Error::Licence), "{error}");
        let package = crate::packages().next().unwrap();
        assert!(matches!(
            setup.unpack(&package, &folder),
            Err(Error::Licence)
        ));
        assert!(!folder.join("cache").exists() && !folder.join("stage").exists());
    }

    /// The folder beside the programs is every app's.
    #[test]
    fn a_build_script_chooses_no_languages() {
        for setup in [
            Setup::new().languages(Languages::Only(Vec::new())),
            Setup::new().program("app.exe"),
        ] {
            assert!(matches!(setup.try_run(), Err(Error::OwnFolderOnly)));
        }
    }

    /// A build for docs.rs stages nothing; the next one has to.
    #[test]
    fn cargo_is_told_every_reason_to_run_again() {
        let watched = Setup::new().manifest("app.manifest").watched();
        for line in [
            "rerun-if-changed=build.rs",
            "rerun-if-changed=app.manifest",
            "rerun-if-env-changed=ALUMINIUM_WINUI_CACHE",
            "rerun-if-env-changed=DOCS_RS",
        ] {
            let line = format!("cargo::{line}");
            assert!(watched.lines().any(|l| l == line), "{line}");
        }
    }

    /// Cargo shows one line of a build script's error.
    #[test]
    fn every_error_is_one_line() {
        let file = || PathBuf::from("file");
        let text = || String::from("why");
        for error in [
            Error::Licence,
            Error::Target(text()),
            Error::NoCache,
            Error::NoTool("curl"),
            Error::Download {
                url: text(),
                why: text(),
                by_hand: file(),
            },
            Error::Hash {
                from: text(),
                found: text(),
                expected: text(),
            },
            Error::Unpack(file(), text()),
            Error::Changed(file()),
            Error::Resources(file(), 1, text()),
            Error::OwnFolderOnly,
            Error::Occupied(file()),
            Error::InUse {
                file: file(),
                by: vec![text(), text()],
            },
            Error::InUse {
                file: file(),
                by: Vec::new(),
            },
            Error::NoWindowsSdk(vec![file(), file()]),
            Error::ResourcesNeedWindows,
            Error::Makepri(text()),
            Error::Language(text(), vec![text()]),
            Error::Manifest(file(), text()),
            Error::Program(file(), text()),
            Error::ProgramNeedsWindows,
        ] {
            let said = error.to_string();
            assert!(!said.contains('\n') && !said.contains("  "), "{said:?}");
        }
    }
}
