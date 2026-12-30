//! The runtime's files, put into a program's folder.

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use crate::deliver::{deliver, Program};
use crate::fetch::{checked, sha256_of, Source};
use crate::manifest::{self, Server};
use crate::pe::{self, Pe};
use crate::pin::{Arch, File, Package, Pin, ENGLISH, RESOURCES};
use crate::{resources, Error, Languages, Result, Setup};

/// The list of classes in a package.
const CLASSES: &str = "runtimes-framework/package.appxfragment";

/// A runtime in a folder.
#[derive(Debug)]
#[non_exhaustive]
pub struct Staged {
    /// The folder.
    pub folder: PathBuf,
    /// The runtime's files in it, with `/` between folders: Microsoft's,
    /// `resources.pri`, licences and the list of them all. Without programs.
    pub paths: Vec<String>,
    /// Their size in bytes.
    pub bytes: u64,
    /// The program that was put there, for [`Setup::program`].
    pub program: Option<PathBuf>,
    /// What the app's developer should know, one sentence each.
    pub notes: Vec<String>,
}

/// Where a package has what a program needs.
pub(crate) fn runtime_folder(package: &str, arch: Arch) -> String {
    match package {
        "Microsoft.Web.WebView2" => format!("runtimes/win-{}/native_uap", arch.name()),
        _ => format!("runtimes-framework/win-{}/native", arch.name()),
    }
}

/// Where a package has `file`. The licences and notices have names beside
/// the program that say whose they are.
fn source(file: &File, arch: Arch) -> String {
    let notice = match file.path {
        "WindowsAppSDK-license.txt" => "license.txt",
        "WebView2-license.txt" => "LICENSE.txt",
        "WindowsAppSDK-notice.txt" | "WebView2-notice.txt" => "NOTICE.txt",
        path => return format!("{}/{path}", runtime_folder(file.package, arch)),
    };
    notice.into()
}

/// The runtime as it will be staged, every byte checked against the pin.
struct Runtime {
    files: Vec<(&'static str, Vec<u8>)>,
    servers: Vec<Server>,
}

/// Makes `resources.pri` of its parts, by name.
type Merge<'a> = &'a dyn Fn(&[(&str, &[u8])]) -> Result<Vec<u8>>;

fn read(file: &Path) -> Result<Vec<u8>> {
    fs::read(file).map_err(|error| Error::File(file.to_path_buf(), error))
}

impl Setup {
    /// Put the runtime for `arch` into `folder`. What an earlier stage put
    /// there and this one does not is removed; every other file stays.
    ///
    /// Every file is checked against the pin, wherever it came from. A
    /// folder that is staged into while its program runs, or that has a file
    /// of another origin in the way, is left as it was; if a stage is
    /// stopped in its last step, the next one finishes it. Links and
    /// junctions inside the folder are followed: they are the app's doing.
    ///
    /// # Errors
    ///
    /// See [`Error`].
    pub fn stage(&self, folder: &Path, arch: Arch) -> Result<Staged> {
        Ok(self.stage_official(folder, arch)?.0)
    }

    /// [`stage`](Self::stage), with the manifest for the programs of a build.
    pub(crate) fn stage_for_build(&self, folder: &Path, arch: Arch) -> Result<(Staged, String)> {
        self.stage_official(folder, arch)
    }

    fn stage_official(&self, folder: &Path, arch: Arch) -> Result<(Staged, String)> {
        if !self.licence {
            return Err(Error::Licence);
        }
        let pin = Pin::of(arch);
        let made = pin.files.iter().find(|(file, _)| file.path == RESOURCES);
        let (made, hash) = made.expect("pin/files.txt has the merged file");
        // The right one may be there from an earlier stage, beside the parts
        // it was made of. If it has to be made, what makes it is looked for
        // before anything is downloaded.
        let there = merged_before(folder, &pin);
        let makepri = match (&there, &self.resources) {
            (None, None) => Some(resources::makepri()?),
            _ => None,
        };
        let from = RefCell::new(PathBuf::from("this folder"));
        let merge = |parts: &[(&str, &[u8])]| match (&self.resources, &makepri) {
            (Some(file), _) => {
                from.replace(file.clone());
                read(file)
            }
            (None, Some(tool)) => {
                from.replace(tool.clone());
                let folder = std::path::absolute(folder)
                    .map_err(|error| Error::File(folder.to_path_buf(), error))?;
                resources::merge(tool, parts, folder.parent().unwrap_or(&folder))
            }
            (None, None) => Ok(there.clone().expect("or there is a tool")),
        };
        self.stage_pin(
            folder,
            &pin,
            &Source::nuget(self.cache.clone())?,
            &|parts| {
                let merged = merge(parts)?;
                let found = sha256_of(&merged);
                if found != *hash || merged.len() as u64 != made.size {
                    let from = from.borrow().clone();
                    return Err(Error::Resources(from, merged.len(), found));
                }
                Ok(merged)
            },
        )
    }

    fn stage_pin(
        &self,
        folder: &Path,
        pin: &Pin,
        source: &Source,
        merge: Merge<'_>,
    ) -> Result<(Staged, String)> {
        let runtime = self.runtime(pin, source, merge)?;
        let program = self.program.as_deref();
        let (manifest, program) = match program {
            None => (self.merged_manifest(&runtime.servers, pin.arch)?, None),
            Some(file) => {
                let (manifest, program) = self.prepared(file, &runtime.servers, pin.arch)?;
                (manifest, Some(program))
            }
        };
        let files: Vec<_> = runtime.files.iter().map(|(p, b)| (*p, &b[..])).collect();
        let write = |to: &Path| {
            let program = program.as_ref().expect("one that is written");
            embed(&program.bytes, to, &manifest, program.language)
        };
        let delivered = program.as_ref().map(|p| Program {
            name: p.name.clone(),
            in_place: same_file(&p.from, &folder.join(&p.name)),
            write: &write,
        });
        let others = pin.files.iter().filter(|(file, _)| !self.wants(file));
        let others: Vec<_> = others.copied().collect();
        let done = deliver(folder, &pin.name, &files, &others, delivered.as_ref())?;
        let replaced = done.replaced.map(|other| {
            format!(
                "{} had the files of {other}, which are replaced by those of {}. If two apps \
                 share that folder, move both to one version of Aluminium",
                folder.display(),
                pin.name
            )
        });
        let note = program.as_ref().and_then(|p| p.note.clone());
        let mut paths: Vec<String> = files.iter().map(|(path, _)| path.to_string()).collect();
        paths.push(crate::pin::LIST.into());
        let bytes: usize = files.iter().map(|(_, bytes)| bytes.len()).sum();
        let staged = Staged {
            folder: folder.to_path_buf(),
            paths,
            bytes: (bytes + done.list.len()) as u64,
            notes: replaced.into_iter().chain(note).collect(),
            program: program.map(|p| folder.join(p.name)),
        };
        Ok((staged, manifest))
    }

    /// Whether the app wants this file: not every language.
    fn wants(&self, file: &File) -> bool {
        match (&self.languages, file.language()) {
            (Languages::Only(names), Some(language)) => {
                let mut names = names.iter().map(String::as_str).chain([ENGLISH]);
                names.any(|n| n.eq_ignore_ascii_case(language))
            }
            _ => true,
        }
    }

    fn runtime(&self, pin: &Pin, source: &Source, merge: Merge<'_>) -> Result<Runtime> {
        if let Languages::Only(wanted) = &self.languages {
            let known = pin.languages();
            let unknown = |w: &&String| !known.iter().any(|k| k.eq_ignore_ascii_case(w));
            if let Some(name) = wanted.iter().find(unknown) {
                let known = known.into_iter().map(String::from).collect();
                return Err(Error::Language(name.clone(), known));
            }
        }
        let mut runtime = Runtime {
            files: Vec::new(),
            servers: Vec::new(),
        };
        for package in &pin.packages {
            let (files, servers) =
                source.package(package, |folder| self.of_package(pin, package, folder))?;
            runtime.files.extend(files);
            runtime.servers.extend(servers);
        }
        let parts: Vec<_> = runtime
            .files
            .iter()
            .filter(|(path, _)| path.ends_with(".pri"))
            .map(|(path, bytes)| (*path, &bytes[..]))
            .collect();
        let merged = merge(&parts)?;
        runtime.files.push((RESOURCES, merged));
        Ok(runtime)
    }

    /// What the unpacked `package` in `folder` has for a program.
    #[allow(clippy::type_complexity)]
    pub(crate) fn of_package(
        &self,
        pin: &Pin,
        package: &Package,
        folder: &Path,
    ) -> Result<(Vec<(&'static str, Vec<u8>)>, Vec<Server>)> {
        let wanted = pin
            .files
            .iter()
            .filter(|(file, _)| file.package == package.name && self.wants(file));
        let files = wanted.map(|(file, hash)| {
            let from = folder.join(source(file, pin.arch));
            Ok((file.path, checked(&from, Some(file.size), hash)?))
        });
        let files = files.collect::<Result<_>>()?;
        let servers = match package.classes {
            None => Vec::new(),
            Some(hash) => {
                let from = folder.join(CLASSES);
                let text = checked(&from, None, hash)?;
                manifest::servers(&String::from_utf8_lossy(&text))
                    .map_err(|why| Error::Manifest(from, why))?
            }
        };
        Ok((files, servers))
    }

    /// The app's manifest with the runtime's classes.
    fn merged_manifest(&self, servers: &[Server], arch: Arch) -> Result<String> {
        let path = self.manifest.clone();
        let path = path.unwrap_or_else(|| PathBuf::from("the manifest"));
        let refused = |why| Error::Manifest(path.clone(), why);
        let app = match &self.manifest {
            Some(file) => Some(manifest::text(&read(file)?).map_err(refused)?),
            None => None,
        };
        manifest::merge(app.as_deref(), servers, arch).map_err(refused)
    }

    /// `file`, checked, and the manifest its copy gets.
    fn prepared(&self, file: &Path, servers: &[Server], arch: Arch) -> Result<(String, Prepared)> {
        let wrong = |why: String| Error::Program(file.to_path_buf(), why);
        if cfg!(not(windows)) {
            return Err(Error::ProgramNeedsWindows);
        }
        let bytes = read(file)?;
        let pe = Pe::read(&bytes).ok_or_else(|| wrong("it is no Windows program".into()))?;
        if pe.arch != Some(arch) {
            return Err(wrong(format!("it is not for {}", arch.name())));
        }
        let name = file.file_name().and_then(|n| n.to_str());
        let name = name.filter(|n| n.to_ascii_lowercase().ends_with(".exe"));
        let name = name.ok_or_else(|| wrong("its name does not end in .exe".into()))?;
        let own = pe.manifest().map_err(wrong)?;
        if own.is_some() && self.manifest.is_some() {
            return Err(wrong(
                "it has a manifest already, which .manifest() would replace".into(),
            ));
        }
        let language = own.as_ref().map_or(0x409, |m| m.language);
        let manifest = match own {
            Some(own) => manifest::merge(Some(&own.text), servers, arch)
                .map_err(|why| Error::Manifest(file.to_path_buf(), why))?,
            None => self.merged_manifest(servers, arch)?,
        };
        let needed = pe.imports();
        let needed = pe::needs_visual_cpp(&needed).join(", ");
        let prepared = Prepared {
            name: name.to_string(),
            from: file.to_path_buf(),
            language,
            note: (!needed.is_empty()).then(|| visual_cpp_note(&needed)),
            bytes,
        };
        Ok((manifest, prepared))
    }
}

/// The merged file of an earlier stage, if it and its parts are this pin's.
fn merged_before(folder: &Path, pin: &Pin) -> Option<Vec<u8>> {
    let mut merged = None;
    for (file, hash) in pin.files.iter().filter(|(f, _)| f.path.ends_with(".pri")) {
        let bytes = checked(&folder.join(file.path), Some(file.size), hash).ok()?;
        if file.path == RESOURCES {
            merged = Some(bytes);
        }
    }
    merged
}

/// A program that a stage takes along.
struct Prepared {
    name: String,
    from: PathBuf,
    bytes: Vec<u8>,
    language: u16,
    note: Option<String>,
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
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

/// Write `program` to `to` with `manifest` in it, and read it back.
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
    let written = read(to)?;
    let there = Pe::read(&written).and_then(|pe| pe.manifest().ok()?);
    if there.is_none_or(|m| m.text != manifest || m.language != language) {
        let why = "Windows did not write the manifest as it was given";
        return Err(Error::Program(to.to_path_buf(), why.into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pin::LIST;
    use crate::scratch::Scratch;

    const FRAGMENT: &str = "<Fragment xmlns='http://schemas.microsoft.com/appx/manifest/foundation\
        /windows10'><InProcessServer><Path>a.dll</Path><ActivatableClass \
        ActivatableClassId='A.One' ThreadingModel='both'/></InProcessServer></Fragment>";

    /// A pin of a small package, whose files are in the cache.
    fn small(root: &Path) -> (Pin, Source) {
        let folder = root.join("cache/Some.Package.1.0");
        let runtime = folder.join(runtime_folder("Some.Package", Arch::X64));
        let mut files = Vec::new();
        for path in ["a.dll", "a.pri", "b.pri", "de-DE/a.mui", "en-us/a.mui"] {
            fs::create_dir_all(runtime.join(path).parent().unwrap()).unwrap();
            fs::write(runtime.join(path), path).unwrap();
            let hash: &str = sha256_of(path.as_bytes()).leak();
            let file = File {
                package: "Some.Package",
                size: path.len() as u64,
                path,
            };
            files.push((file, hash));
        }
        fs::write(folder.join(CLASSES), FRAGMENT).unwrap();
        let pin = Pin {
            name: "small".into(),
            arch: Arch::X64,
            packages: vec![Package {
                name: "Some.Package",
                version: "1.0",
                sha512: "",
                classes: Some(sha256_of(FRAGMENT.as_bytes()).leak()),
            }],
            files,
        };
        (pin, Source::nowhere(root.join("cache")))
    }

    fn joined(parts: &[(&str, &[u8])]) -> Result<Vec<u8>> {
        let names: Vec<_> = parts.iter().map(|(name, _)| *name).collect();
        Ok(names.join("+").into_bytes())
    }

    fn list(folder: &Path) -> String {
        fs::read_to_string(folder.join(LIST)).unwrap()
    }

    #[test]
    fn the_stage_has_the_pins_files_and_the_languages_asked_for() {
        let root = Scratch::new();
        let (pin, source) = small(&root);
        let to = root.join("app");
        let all = Setup::new();
        let (staged, manifest) = all.stage_pin(&to, &pin, &source, &joined).unwrap();
        assert_eq!(fs::read(to.join(RESOURCES)).unwrap(), b"a.pri+b.pri");
        assert_eq!(staged.paths.len(), 7);
        let bytes = staged
            .paths
            .iter()
            .map(|p| fs::read(to.join(p)).unwrap().len());
        assert_eq!(bytes.sum::<usize>() as u64, staged.bytes);
        assert!(manifest.contains("\"A.One\""));
        // Fewer languages, English always.
        let none = Setup::new().languages(Languages::Only(Vec::new()));
        none.stage_pin(&to, &pin, &source, &joined).unwrap();
        assert_eq!(
            list(&to),
            "# Put here by aluminium-winui-setup: small\n\
             a.dll\na.pri\nb.pri\nen-us/a.mui\nresources.pri\nwinui-files.txt\n"
        );
        let german = Setup::new().languages(Languages::Only(vec!["DE-de".into()]));
        german.stage_pin(&to, &pin, &source, &joined).unwrap();
        assert!(to.join("de-DE/a.mui").exists());
    }

    /// With the error the folder stays as it was, whatever the error is.
    #[test]
    fn a_stage_that_cannot_be_leaves_the_folder_as_it_was() {
        let root = Scratch::new();
        let (pin, source) = small(&root);
        let to = root.join("app");
        Setup::new().stage_pin(&to, &pin, &source, &joined).unwrap();
        fs::write(to.join("a.dll"), "of an earlier version").unwrap();
        let unknown = Setup::new().languages(Languages::Only(vec!["xx".into()]));
        let error = unknown.stage_pin(&to, &pin, &source, &joined);
        assert!(matches!(error, Err(Error::Language(..))));
        let broken = root.join("app.manifest");
        fs::write(&broken, "<assembly>").unwrap();
        let error = Setup::new()
            .manifest(broken)
            .stage_pin(&to, &pin, &source, &joined);
        assert!(matches!(error, Err(Error::Manifest(..))));
        let error = Setup::new().stage_pin(&to, &pin, &source, &|_| Err(Error::NoCache));
        assert!(matches!(error, Err(Error::NoCache)));
        // A file of the cache is wrong, and there is no network.
        let cached = root.join("cache/Some.Package.1.0");
        fs::write(cached.join(CLASSES), "<Fragment/>").unwrap();
        let error = Setup::new().stage_pin(&to, &pin, &source, &joined);
        assert!(matches!(error, Err(Error::Download { .. })));
        let now = fs::read_to_string(to.join("a.dll")).unwrap();
        assert_eq!(now, "of an earlier version");
        assert_eq!(list(&to).lines().count(), 8);
    }

    /// Another pin's files are said to be replaced, by both names.
    #[test]
    fn the_note_names_both_pins() {
        let root = Scratch::new();
        let (mut pin, source) = small(&root);
        let to = root.join("app");
        let stage = |pin: &Pin| Setup::new().stage_pin(&to, pin, &source, &joined);
        assert_eq!(stage(&pin).unwrap().0.notes, [""; 0]);
        pin.name = "other".into();
        let notes = stage(&pin).unwrap().0.notes;
        assert_eq!(notes.len(), 1);
        assert!(notes[0].contains("of small,") && notes[0].contains("of other."));
        assert_eq!(stage(&pin).unwrap().0.notes, [""; 0]);
    }

    /// A part that changed: the merged file made of the old one, right or
    /// not by its own hash, is not taken again.
    #[test]
    fn a_merged_file_counts_only_beside_its_parts() {
        let root = Scratch::new();
        let (mut pin, source) = small(&root);
        let to = root.join("app");
        let merged = "a.pri+b.pri";
        pin.files.push((
            File {
                package: "-",
                size: merged.len() as u64,
                path: RESOURCES,
            },
            sha256_of(merged.as_bytes()).leak(),
        ));
        assert_eq!(merged_before(&to, &pin), None);
        Setup::new().stage_pin(&to, &pin, &source, &joined).unwrap();
        assert_eq!(merged_before(&to, &pin).unwrap(), merged.as_bytes());
        let part = pin.files.iter().position(|(f, _)| f.path == "a.pri");
        pin.files[part.unwrap()].1 = sha256_of(b"new").leak();
        assert_eq!(merged_before(&to, &pin), None);
    }

    #[test]
    fn a_program_that_cannot_be_staged_is_said() {
        let root = Scratch::new();
        let file = root.join("app.exe");
        let setup = Setup::new().program(&file);
        let prepare = |bytes: &[u8]| {
            fs::write(&file, bytes).unwrap();
            setup.prepared(&file, &[], Arch::X64).map(|(m, _)| m)
        };
        let wide: Vec<u8> = "<assembly/>"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let utf16 = prepare(&pe::tests::program("a.dll", &wide));
        if cfg!(not(windows)) {
            assert!(matches!(utf16, Err(Error::ProgramNeedsWindows)));
            return;
        }
        assert!(utf16.unwrap_err().to_string().contains("UTF-16"));
        assert!(prepare(b"no program").is_err());
        let own = include_bytes!("../tests/reference/app.manifest");
        assert!(prepare(&pe::tests::program("a.dll", own)).is_ok());
        // Neither manifest is dropped for the other.
        let both = setup.clone().manifest("app.manifest");
        assert!(both.prepared(&file, &[], Arch::X64).is_err());
        let arm = setup.prepared(&file, &[], Arch::Arm64);
        assert!(matches!(arm, Err(Error::Program(..))));
    }
}
