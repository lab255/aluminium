//! Writes what follows from the pin of the WinUI runtime. In this folder:
//!
//! - `cargo run -- lists`: the lists of files in `aluminium-winui-setup/pin`,
//!   from the packages in `packages.txt` and the names in `files.txt`. On
//!   Windows, as `resources.pri` is made there; elsewhere only while the
//!   parts it is made of are the same.
//! - `cargo run -- bindings`: `aluminium-winui-launch/src/bindings.rs`, for
//!   the names below.
//!
//! docs/WINUI.md, "Moving the pin", has the whole of it.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use aluminium_winui_setup::{packages, Setup};
use sha2::{Digest as _, Sha256};

const SETUP: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../aluminium-winui-setup/pin/"
);
const BINDINGS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../src/bindings.rs");

/// The list of classes in a package.
const CLASSES: &str = "runtimes-framework/package.appxfragment";

const NAMES: &str = "
Windows.UI.Xaml.Interop.TypeName
Microsoft.UI.Dispatching.DispatcherQueue::{GetForCurrentThread,TryEnqueue}
Microsoft.UI.Xaml.Application::{CreateInstance,Start,Current,Resources}
Microsoft.UI.Xaml.ApplicationInitializationCallback
Microsoft.UI.Xaml.IApplicationOverrides
Microsoft.UI.Xaml.LaunchActivatedEventArgs::{}
Microsoft.UI.Xaml.ResourceDictionary::{MergedDictionaries}
Microsoft.UI.Xaml.Markup.IXamlMetadataProvider
Microsoft.UI.Xaml.Markup.XamlReader::{Load}
Microsoft.UI.Xaml.XamlTypeInfo.XamlControlsXamlMetaDataProvider::{CreateInstance,GetXamlType,GetXamlTypeByFullName,GetXmlnsDefinitions}
Microsoft.UI.Xaml.Controls.XamlControlsResources::{CreateInstance}
Microsoft.UI.Xaml.UIElement::{Focus}
Microsoft.UI.Xaml.FocusState
Microsoft.UI.Xaml.Controls.TextBox::{Text}
Microsoft.UI.Xaml.Window::{CreateInstance,Content,Activate,Close,Title}
";

fn main() -> Result<(), Box<dyn Error>> {
    let what = std::env::args().nth(1).unwrap_or_default();
    let write = match &*what {
        "lists" => lists,
        "bindings" => bindings,
        _ => return Err("say `lists` or `bindings`".into()),
    };
    // Unpacked anew each time: 270 MB, gone at the end. In `target`, where
    // Microsoft's files may lie.
    let folder = std::env::current_exe()?.with_file_name(format!("pin-{}", std::process::id()));
    let folder = Fresh::new(folder)?;
    let mut unpacked = BTreeMap::new();
    let setup = Setup::new().accept_microsoft_licence();
    packages()
        .try_for_each(|package| {
            let to = folder.join(package.name);
            setup.unpack(&package, &to)?;
            unpacked.insert(package.name, to.join("package"));
            Ok(())
        })
        .and_then(|()| write(&unpacked, &folder))
}

/// A folder that this program made, gone when it is dropped.
struct Fresh(PathBuf);

impl Fresh {
    /// An error if it is there: then it is somebody's.
    fn new(folder: PathBuf) -> Result<Self, String> {
        match fs::create_dir(&folder) {
            Ok(()) => Ok(Self(folder)),
            Err(error) => Err(format!("{}: {error}", folder.display())),
        }
    }
}

impl std::ops::Deref for Fresh {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Fresh {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

type Unpacked = BTreeMap<&'static str, PathBuf>;

fn hash(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// The `.mui` files under `folder`, with `/` between folders.
fn texts(folder: &Path) -> Result<BTreeSet<String>, Box<dyn Error>> {
    let mut found = BTreeSet::new();
    for language in fs::read_dir(folder)? {
        let language = language?;
        if !language.file_type()?.is_dir() {
            continue;
        }
        for file in fs::read_dir(language.path())? {
            let file = file?.file_name();
            let path = format!("{}/{}", language.file_name().display(), file.display());
            if path.ends_with(".mui") {
                found.insert(path);
            }
        }
    }
    Ok(found)
}

/// The hash of a package's list of classes. That it has none is a decision,
/// `-` in `packages.txt`; every other failure is an error.
fn classes(file: &Path, before: &str) -> Result<String, String> {
    match fs::read(file) {
        Ok(bytes) => Ok(hash(&bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound && before == "-" => Ok("-".into()),
        Err(error) => Err(format!("{}: {error}", file.display())),
    }
}

/// The two lines of `resources.pri`, or `None` for those that are there:
/// only when it cannot be made here and no part of it changed.
fn merged(
    made: Result<Vec<u8>, String>,
    changed: bool,
    path: &str,
) -> Result<Option<(String, String)>, String> {
    match made {
        Ok(bytes) => {
            let (size, hash) = (bytes.len(), hash(&bytes));
            Ok(Some((
                format!("- {size} {size} {path}\n"),
                format!("{hash} {hash} {path}\n"),
            )))
        }
        Err(_) if !changed => Ok(None),
        Err(why) => Err(format!(
            "a part of {path} changed, so it has to be made: {why}"
        )),
    }
}

/// The lines of the parts of the merged file `made` in a list of hashes.
fn parts_in(hashes: &str, made: &str) -> BTreeSet<String> {
    let parts = hashes.lines().filter(|l| {
        !l.starts_with('#') && l.ends_with(".pri") && !l.ends_with(&format!(" {made}"))
    });
    parts.map(String::from).collect()
}

/// Which files is a decision: those of the lists stay, and a new one is
/// added to `files.txt` by hand, with any size. The languages are what the
/// packages have.
fn lists(unpacked: &Unpacked, work: &Path) -> Result<(), Box<dyn Error>> {
    let read = |name: &str| fs::read_to_string(format!("{SETUP}{name}"));
    let (files, hashes, pin) = (
        read("files.txt")?,
        read("sha256.txt")?,
        read("packages.txt")?,
    );
    let note = |list: &str| -> String {
        let lines = list.lines().take_while(|l| l.starts_with('#'));
        lines.map(|l| format!("{l}\n")).collect()
    };
    let (mut new_files, mut new_hashes) = (note(&files), note(&hashes));

    // Package and path, in the order of the list; the texts where they were.
    let mut names: Vec<(&str, String)> = Vec::new();
    for line in files.lines().filter(|l| !l.starts_with('#')) {
        let words: Vec<&str> = line.splitn(4, ' ').collect();
        let [package, _, _, path] = words[..] else {
            return Err(format!("files.txt: {line}").into());
        };
        if !path.ends_with(".mui") {
            names.push((package, path.into()));
        } else if !names
            .iter()
            .any(|(p, n)| *p == package && n.ends_with(".mui"))
        {
            let runtime = |arch| unpacked[package].join(runtime(package, arch));
            let all = texts(&runtime("x64"))?;
            if all != texts(&runtime("arm64"))? {
                return Err(format!("{package}: other languages on x64 than on arm64").into());
            }
            let mut all: Vec<String> = all.into_iter().collect();
            all.sort_by_key(|n| n.to_lowercase());
            names.extend(all.into_iter().map(|n| (package, n)));
        }
    }
    let old = |list: &str, path: &str| {
        let line = list.lines().find(|l| l.ends_with(&format!(" {path}")));
        line.map(|l| format!("{l}\n"))
    };
    let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
    // The one that is made comes last, after its parts.
    names.sort_by_key(|(package, _)| *package == "-");
    for (package, path) in names {
        if package == "-" {
            let parts: Vec<_> = parts.iter().map(|(n, b)| (n.as_str(), &b[..])).collect();
            let made = Setup::merged_resources(&parts, work).map_err(|e| e.to_string());
            // One less is a change too.
            let changed = parts_in(&hashes, &path) != parts_in(&new_hashes, &path);
            let lines = match merged(made, changed, &path)? {
                Some(lines) => lines,
                None => (
                    old(&files, &path).ok_or("files.txt without it")?,
                    old(&hashes, &path).ok_or("sha256.txt without it")?,
                ),
            };
            new_files.push_str(&lines.0);
            new_hashes.push_str(&lines.1);
            continue;
        }
        let bytes = |arch| {
            let notice = match &*path {
                "WindowsAppSDK-license.txt" => "license.txt",
                "WebView2-license.txt" => "LICENSE.txt",
                "WindowsAppSDK-notice.txt" | "WebView2-notice.txt" => "NOTICE.txt",
                _ => "",
            };
            let file = match notice {
                "" => unpacked[package].join(runtime(package, arch)).join(&path),
                notice => unpacked[package].join(notice),
            };
            fs::read(&file).map_err(|error| format!("{}: {error}", file.display()))
        };
        let (x64, arm64) = (bytes("x64")?, bytes("arm64")?);
        new_files.push_str(&format!("{package} {} {} {path}\n", x64.len(), arm64.len()));
        let line = format!("{} {} {path}\n", hash(&x64), hash(&arm64));
        if path.ends_with(".pri") {
            if x64 != arm64 {
                return Err(format!("{path} is not the same on x64 and arm64").into());
            }
            parts.push((path, x64));
        }
        new_hashes.push_str(&line);
    }

    let mut new_pin = String::new();
    for line in pin.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        match words[..] {
            [name, version, sha512, before] if unpacked.contains_key(name) => {
                let classes = classes(&unpacked[name].join(CLASSES), before)?;
                new_pin.push_str(&format!("{name} {version} {sha512} {classes}\n"));
            }
            _ => new_pin.push_str(&format!("{line}\n")),
        }
    }
    for (name, old, new) in [
        ("files.txt", files, new_files),
        ("sha256.txt", hashes, new_hashes),
        ("packages.txt", pin, new_pin),
    ] {
        let said = if old == new { "the same" } else { "written" };
        fs::write(format!("{SETUP}{name}"), new)?;
        println!("{SETUP}{name}: {said}");
    }
    Ok(())
}

fn runtime(package: &str, arch: &str) -> String {
    match package {
        "Microsoft.Web.WebView2" => format!("runtimes/win-{arch}/native_uap"),
        _ => format!("runtimes-framework/win-{arch}/native"),
    }
}

fn bindings(unpacked: &Unpacked, _: &Path) -> Result<(), Box<dyn Error>> {
    let mut bindgen = windows_bindgen::builder();
    bindgen.input_default();
    for (package, metadata) in [
        ("Microsoft.WindowsAppSDK.Foundation", "metadata"),
        (
            "Microsoft.WindowsAppSDK.InteractiveExperiences",
            "metadata/10.0.18362.0",
        ),
        ("Microsoft.WindowsAppSDK.WinUI", "metadata"),
        (
            "Microsoft.Web.WebView2",
            "lib/Microsoft.Web.WebView2.Core.winmd",
        ),
    ] {
        bindgen.input(unpacked[package].join(metadata));
    }
    for name in NAMES.lines().filter(|l| !l.is_empty()) {
        bindgen.filter(name);
    }
    bindgen
        .composes(["Microsoft.UI.Xaml.Application"])
        .implement("Microsoft.UI.Xaml.IApplicationOverrides")
        .implement("Microsoft.UI.Xaml.Markup.IXamlMetadataProvider")
        .output(BINDINGS)
        .write();
    println!("{BINDINGS}: written");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_list_of_classes_that_is_known_to_be_missing_may_be() {
        let missing = Path::new("no such file");
        assert_eq!(classes(missing, "-").unwrap(), "-");
        assert!(classes(missing, "ab12").is_err());
        // It is there and cannot be read.
        assert!(classes(Path::new(env!("CARGO_MANIFEST_DIR")), "-").is_err());
        let there = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        assert_eq!(classes(&there, "-").unwrap().len(), 64);
    }

    #[test]
    fn a_folder_that_was_there_is_not_deleted() {
        let folder = std::env::current_exe().unwrap().with_file_name("pin-test");
        let made = Fresh::new(folder.clone()).unwrap();
        fs::write(folder.join("notes"), "").unwrap();
        assert!(Fresh::new(folder.clone()).is_err());
        assert!(folder.join("notes").exists());
        drop(made);
        assert!(!folder.exists());
    }

    #[test]
    fn a_part_less_or_more_is_a_change() {
        let list = "# a.pri\n1 1 a.pri\n2 2 b.pri\n3 3 c.dll\n4 4 r.pri\n";
        let parts = |list: &str| parts_in(list, "r.pri");
        assert_eq!(parts(list).len(), 2);
        assert_eq!(parts(&list.replace("4 4", "5 5")), parts(list));
        for other in [
            list.replace("2 2 b.pri\n", ""),
            list.replace("2 2 b.pri", "9 9 b.pri"),
            format!("{list}7 7 d.pri\n"),
        ] {
            assert_ne!(parts(&other), parts(list));
        }
    }

    #[test]
    fn a_changed_part_never_keeps_the_old_merged_file() {
        let not_here = || Err("Windows only".to_string());
        assert_eq!(merged(not_here(), false, "r.pri"), Ok(None));
        assert!(merged(not_here(), true, "r.pri").is_err());
        for changed in [false, true] {
            let (size, hashes) = merged(Ok(b"new".into()), changed, "r.pri")
                .unwrap()
                .unwrap();
            assert_eq!(size, "- 3 3 r.pri\n");
            assert_eq!(hashes, format!("{0} {0} r.pri\n", hash(b"new")));
        }
    }
}
