//! The runtime's files, put into a program's folder.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::fetch::Source;
use crate::manifest::{self, Server};
use crate::pe::{self, Pe};
use crate::pin::{self, Arch, Package, RESOURCES};
use crate::{resources, Error, Languages, Result, Setup};

/// What `stage` put into the folder, one path a line: what an app ships
/// beside its program.
pub(crate) const LIST: &str = "winui-files.txt";

/// XAML falls back to these texts.
const ENGLISH: &str = "en-us";

/// A runtime in a folder.
#[derive(Debug)]
#[non_exhaustive]
pub struct Staged {
    /// The folder.
    pub folder: PathBuf,
    /// How many files it put or found there: Microsoft's, `resources.pri`,
    /// licences and the list of them all. Without the program.
    pub files: usize,
    /// Their size in bytes.
    pub bytes: u64,
    /// What the app's developer should know, one sentence each.
    pub notes: Vec<String>,
    pub(crate) servers: Vec<Server>,
}

/// Where a package has what a program needs.
pub(crate) fn runtime_folder(package: &Package, arch: Arch) -> String {
    match package.name {
        "Microsoft.Web.WebView2" => format!("runtimes/win-{}/native_uap", arch.name()),
        _ => format!("runtimes-framework/win-{}/native", arch.name()),
    }
}

/// The licences and notices, by their names in the package and beside the
/// program. The other packages have the same licence and no notices.
const LICENCES: [(&str, &str, &str); 4] = [
    (
        "Microsoft.WindowsAppSDK.WinUI",
        "license.txt",
        "WindowsAppSDK-license.txt",
    ),
    (
        "Microsoft.WindowsAppSDK.WinUI",
        "NOTICE.txt",
        "WindowsAppSDK-notice.txt",
    ),
    (
        "Microsoft.Web.WebView2",
        "LICENSE.txt",
        "WebView2-license.txt",
    ),
    (
        "Microsoft.Web.WebView2",
        "NOTICE.txt",
        "WebView2-notice.txt",
    ),
];

/// A stage that is being filled.
struct Filling<'a> {
    folder: &'a Path,
    paths: BTreeSet<String>,
    bytes: u64,
}

impl Filling<'_> {
    /// Put `content` at `path`. A file that has it already is left alone: a
    /// program that runs keeps its DLLs open, and Windows writes to none.
    fn put(&mut self, path: &str, content: &[u8]) -> Result<()> {
        let to = self.folder.join(path);
        let failed = |error| Error::File(to.clone(), error);
        if fs::read(&to).ok().as_deref() != Some(content) {
            let parent = to.parent().expect("inside the folder");
            fs::create_dir_all(parent).map_err(failed)?;
            fs::write(&to, content).map_err(failed)?;
        }
        self.bytes += content.len() as u64;
        self.paths.insert(path.to_string());
        Ok(())
    }
}

fn read(file: &Path) -> Result<Vec<u8>> {
    fs::read(file).map_err(|error| Error::File(file.to_path_buf(), error))
}

impl Setup {
    /// Put the runtime for `arch` into `folder`. What an earlier run put
    /// there and this one does not is removed.
    ///
    /// # Errors
    ///
    /// See [`Error`]. A folder may be left half filled; the program's own
    /// check ([`check`](crate::check())) names what it lacks.
    pub fn stage(&self, folder: &Path, arch: Arch) -> Result<Staged> {
        if !self.licence {
            return Err(Error::Licence);
        }
        // Before anything is downloaded.
        let makepri = match &self.resources {
            Some(_) => None,
            None => Some(resources::makepri()?),
        };
        let source = Source::nuget(self.cache.clone())?;
        let packages: Vec<(Package, PathBuf)> = pin::packages()
            .map(|package| Ok((package, source.package(&package)?)))
            .collect::<Result<_>>()?;
        self.fill(folder, arch, &packages, |parts| {
            match (&self.resources, &makepri) {
                (Some(file), _) => read(file),
                (None, Some(tool)) => resources::merge(tool, parts),
                (None, None) => unreachable!("one or the other"),
            }
        })
    }

    fn fill(
        &self,
        folder: &Path,
        arch: Arch,
        packages: &[(Package, PathBuf)],
        merge: impl FnOnce(&[PathBuf]) -> Result<Vec<u8>>,
    ) -> Result<Staged> {
        let before = fs::read_to_string(folder.join(LIST)).unwrap_or_default();
        let mut stage = Filling {
            folder,
            paths: BTreeSet::new(),
            bytes: 0,
        };
        let mut parts = Vec::new();
        for file in pin::files(arch) {
            let (package, unpacked) = packages
                .iter()
                .find(|(p, _)| p.name == file.package)
                .expect("pin/files.txt names packages of pin/packages.txt");
            let from = unpacked.join(runtime_folder(package, arch)).join(file.path);
            let content = read(&from)?;
            if content.len() as u64 != file.size {
                return Err(Error::Pin(from, file.size));
            }
            stage.put(file.path, &content)?;
            if file.path.ends_with(".pri") {
                parts.push(from);
            }
        }
        let mut servers = Vec::new();
        let mut known = BTreeSet::new();
        for (package, unpacked) in packages {
            self.put_languages(
                &mut stage,
                &unpacked.join(runtime_folder(package, arch)),
                &mut known,
            )?;
            // WinUI's has the classes of WebView2, which has none itself.
            let fragment = unpacked.join("runtimes-framework/package.appxfragment");
            if fragment.is_file() {
                let text = String::from_utf8_lossy(&read(&fragment)?).into_owned();
                servers.extend(manifest::servers(&text));
            }
        }
        if let Languages::Only(wanted) = &self.languages {
            if let Some(name) = wanted.iter().find(|w| !known.contains(&w.to_lowercase())) {
                return Err(Error::Language(name.clone(), known.into_iter().collect()));
            }
        }
        for (name, from, to) in LICENCES {
            let found = packages.iter().find(|(p, _)| p.name == name);
            let (_, unpacked) = found.expect("a package of pin/packages.txt");
            stage.put(to, &read(&unpacked.join(from))?)?;
        }
        stage.put(RESOURCES, &merge(&parts)?)?;

        stage.paths.insert(LIST.into());
        let list: String = stage.paths.iter().map(|p| format!("{p}\n")).collect();
        stage.put(LIST, list.as_bytes())?;
        for old in before.lines().filter(|old| !stage.paths.contains(*old)) {
            // Only what is inside the folder: the list is a file anyone
            // may have edited.
            let inside = |c| matches!(c, std::path::Component::Normal(_));
            if !old.is_empty() && Path::new(old).components().all(inside) {
                let _ = fs::remove_file(folder.join(old));
                if let Some(parent) = Path::new(old).parent().filter(|p| *p != Path::new("")) {
                    // Only if it is empty.
                    let _ = fs::remove_dir(folder.join(parent));
                }
            }
        }
        Ok(Staged {
            folder: folder.to_path_buf(),
            files: stage.paths.len(),
            bytes: stage.bytes,
            notes: Vec::new(),
            servers,
        })
    }

    /// The texts of `runtime`, `<language>/<dll>.mui`, that the app wants.
    /// `known` gets every language there is, in small letters.
    fn put_languages(
        &self,
        stage: &mut Filling<'_>,
        runtime: &Path,
        known: &mut BTreeSet<String>,
    ) -> Result<()> {
        let list = |folder: &Path| -> Result<Vec<PathBuf>> {
            let failed = |error| Error::File(folder.to_path_buf(), error);
            let entries = fs::read_dir(folder).map_err(failed)?;
            entries.map(|e| Ok(e.map_err(failed)?.path())).collect()
        };
        for folder in list(runtime)?.iter().filter(|p| p.is_dir()) {
            let language = folder.file_name().unwrap_or_default().to_string_lossy();
            for file in list(folder)? {
                if file.extension().is_none_or(|e| e != "mui") {
                    continue;
                }
                known.insert(language.to_lowercase());
                let wanted = match &self.languages {
                    Languages::All => true,
                    Languages::Only(names) => {
                        let mut names = names.iter().map(String::as_str).chain([ENGLISH]);
                        names.any(|n| n.eq_ignore_ascii_case(&language))
                    }
                };
                if wanted {
                    let name = file.file_name().unwrap_or_default().to_string_lossy();
                    stage.put(&format!("{language}/{name}"), &read(&file)?)?;
                }
            }
        }
        Ok(())
    }

    /// The app's manifest with the runtime's classes.
    pub(crate) fn merged_manifest(&self, staged: &Staged) -> Result<String> {
        let (app, path) = match &self.manifest {
            Some(path) => {
                let failed = |error| Error::File(path.clone(), error);
                let text = fs::read_to_string(path).map_err(failed)?;
                (Some(text), path.clone())
            }
            None => (None, PathBuf::from("the manifest")),
        };
        manifest::merge(app.as_deref(), &staged.servers).map_err(|why| Error::Manifest(path, why))
    }

    /// Put a copy of `program` into the folder of `staged`, with the
    /// runtime's classes in its manifest. The manifest is the one the
    /// program has, or the one of [`manifest`](Setup::manifest).
    ///
    /// The copy is another file than `program`: sign it after this.
    ///
    /// # Errors
    ///
    /// When it is no program for `arch`, and anywhere but on Windows, which
    /// has the functions that write a program's manifest.
    pub fn add_program(&self, staged: &mut Staged, program: &Path, arch: Arch) -> Result<PathBuf> {
        let wrong = |why: String| Error::Program(program.to_path_buf(), why);
        let bytes = read(program)?;
        let pe = Pe::read(&bytes).ok_or_else(|| wrong("it is no Windows program".into()))?;
        if pe.arch != Some(arch) {
            return Err(wrong(format!("it is not for {}", arch.name())));
        }
        let own = pe.manifest();
        let language = own.as_ref().map_or(0x409, |m| m.language);
        let text = match (&self.manifest, own) {
            (None, Some(own)) => manifest::merge(Some(&own.text), &staged.servers)
                .map_err(|why| Error::Manifest(program.to_path_buf(), why))?,
            _ => self.merged_manifest(staged)?,
        };
        let needed = pe.imports();
        let needed = pe::needs_visual_cpp(&needed);
        if !needed.is_empty() {
            staged.notes.push(visual_cpp_note(&needed.join(", ")));
        }
        let name = program
            .file_name()
            .ok_or_else(|| wrong("it has no name".into()))?;
        let to = staged.folder.join(name);
        embed(&bytes, &to, &text, language)?;
        Ok(to)
    }
}

pub(crate) fn visual_cpp_note(needs: &str) -> String {
    format!(
        "the program needs {needs}, which Windows does not have (Microsoft's Visual C++ \
         Redistributable installs it). Build it with RUSTFLAGS=-Ctarget-feature=+crt-static, so \
         that it needs nothing installed"
    )
}

#[cfg(not(windows))]
fn embed(_: &[u8], _: &Path, _: &str, _: u16) -> Result<()> {
    Err(Error::ProgramNeedsWindows)
}

/// Write `program` to `to` with `manifest` in it.
#[cfg(windows)]
fn embed(program: &[u8], to: &Path, manifest: &str, language: u16) -> Result<()> {
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::ffi::OsStrExt as _;

    #[link(name = "kernel32")]
    extern "system" {
        fn BeginUpdateResourceW(file: *const u16, delete: i32) -> *mut c_void;
        fn UpdateResourceW(
            update: *mut c_void,
            kind: *const u16,
            name: *const u16,
            language: u16,
            data: *const c_void,
            size: u32,
        ) -> i32;
        fn EndUpdateResourceW(update: *mut c_void, discard: i32) -> i32;
    }

    let failed = |error| Error::File(to.to_path_buf(), error);
    fs::write(to, program).map_err(failed)?;
    let file: Vec<u16> = to.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the path ends in a zero; type 24 and name 1 are numbers in
    // place of names, as the API takes them; the data outlives the call that
    // copies it; the handle is used until `EndUpdateResourceW` alone.
    unsafe {
        let update = BeginUpdateResourceW(file.as_ptr(), 0);
        if update.is_null() {
            return Err(failed(io::Error::last_os_error()));
        }
        let put = UpdateResourceW(
            update,
            std::ptr::without_provenance(24),
            std::ptr::without_provenance(1),
            language,
            manifest.as_ptr().cast(),
            manifest.len() as u32,
        );
        let why = io::Error::last_os_error();
        if put == 0 {
            EndUpdateResourceW(update, 1);
            return Err(failed(why));
        }
        if EndUpdateResourceW(update, 0) == 0 {
            return Err(failed(io::Error::last_os_error()));
        }
    }
    Ok(())
}
