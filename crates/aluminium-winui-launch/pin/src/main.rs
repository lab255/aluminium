//! Writes what follows from the pin of the WinUI runtime. On any system, in
//! this folder:
//!
//! - `cargo run -- lists`: the lists of files in `aluminium-winui-setup/pin`,
//!   from the packages in `packages.txt` and the names in `files.txt`.
//! - `cargo run -- bindings`: `aluminium-winui-launch/src/bindings.rs`, for
//!   the names below.
//!
//! docs/WINUI.md, "Moving the pin", has the whole of it.

use std::collections::{BTreeMap, BTreeSet};
use std::error::Error;
use std::fs;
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
    // Unpacked anew each time: 270 MB, gone at the end.
    let folder = std::env::temp_dir().join(format!("aluminium-winui-pin-{}", std::process::id()));
    let mut unpacked = BTreeMap::new();
    let setup = Setup::new().accept_microsoft_licence();
    let done = packages()
        .try_for_each(|package| {
            let to = folder.join(package.name);
            setup.unpack(&package, &to)?;
            unpacked.insert(package.name, to.join("package"));
            Ok(())
        })
        .and_then(|()| write(&unpacked));
    let _ = fs::remove_dir_all(&folder);
    done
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

/// Which files is a decision: those of the lists stay, and a new one is
/// added to `files.txt` by hand, with any size. The languages are what the
/// packages have. `resources.pri` stays as it is: staging on Windows says the
/// new size and hash in its error.
fn lists(unpacked: &Unpacked) -> Result<(), Box<dyn Error>> {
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
    for (package, path) in names {
        if package == "-" {
            let old = |list: &str| {
                let line = list.lines().find(|l| l.ends_with(&format!(" {path}")));
                line.map(|l| format!("{l}\n")).ok_or("a list without it")
            };
            new_files.push_str(&old(&files)?);
            new_hashes.push_str(&old(&hashes)?);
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
        new_hashes.push_str(&format!("{} {} {path}\n", hash(&x64), hash(&arm64)));
    }

    let mut new_pin = String::new();
    for line in pin.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        match words[..] {
            [name, version, sha512, _] if unpacked.contains_key(name) => {
                let classes = fs::read(unpacked[name].join(CLASSES));
                let classes = classes.map_or("-".into(), |bytes| hash(&bytes));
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

fn bindings(unpacked: &Unpacked) -> Result<(), Box<dyn Error>> {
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
