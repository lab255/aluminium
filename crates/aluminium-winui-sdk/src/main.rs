//! The Windows App SDK, for `aluminium-winui`'s bindings and for a program
//! that shows WinUI controls. The SDK's packages come from nuget.org at one exact
//! version, checked against the hashes below, and stay in `target/`.
//!
//! ```text
//! winui-sdk bindings                     write src/bindings.rs
//! winui-sdk check                        name what filter.txt has wrong
//! winui-sdk manifest                     write runtime/app.manifest
//! winui-sdk stage <dir> [x64|arm64] [languages]
//!                                        put the runtime's files into <dir>;
//!                                        languages: "all" (the default) or
//!                                        a list such as "en-us,de-DE"
//! ```

use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const VERSION: &str = "2.7.2";

/// The packages with what WinUI needs: name, version, SHA-256. The others
/// of the SDK (AI, machine learning, widgets) are not needed.
const PACKAGES: [(&str, &str, &str); 4] = [
    (
        "windowsappsdk.foundation",
        VERSION,
        "a9adc6a1b868aa3ff4b726a27998f2c6d40de025ca3aa5f695d7d93b04062b38",
    ),
    (
        "windowsappsdk.interactiveexperiences",
        VERSION,
        "0c13e1aa123401481ae230b313d40304084002256013925aee96c89f372744b5",
    ),
    (
        "windowsappsdk.winui",
        VERSION,
        "59eda5a550a80c0613d4ad8529b51241fbbbcec20da8a029fd9931e71f2b6435",
    ),
    // WinUI's web view control is made of this one's classes. The version
    // is the one WinUI's package asks for.
    (
        "web.webview2",
        "1.0.3719.77",
        "2f6be3a10a1a8d6d1fde986af4131dab344f8181fffe75590824e0f4b037ed73",
    ),
];

/// Runtime files no program needs that only shows windows: installers and
/// restarters for packaged apps, push notifications.
const NOT_NEEDED: [&str; 3] = [
    "DeploymentAgent.exe",
    "RestartAgent.exe",
    "PushNotificationsLongRunningTask.ProxyStub.dll",
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args.as_slice() {
        ["bindings"] => bindings(),
        ["check"] => check(),
        ["manifest"] => manifest(),
        ["stage", dir] => stage(Path::new(dir), "x64", "all"),
        ["stage", dir, arch] => stage(Path::new(dir), arch, "all"),
        ["stage", dir, arch, languages] => stage(Path::new(dir), arch, languages),
        _ => Err(
            "usage: winui-sdk bindings | check | manifest | stage <dir> [arch] [languages]".into(),
        ),
    };
    if let Err(error) = done {
        eprintln!("winui-sdk: {error}");
        std::process::exit(1);
    }
}

/// `crates/aluminium-winui`.
fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../aluminium-winui")
}

/// Where the packages are unpacked.
fn work_dir() -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| crate_dir().join("../../target"), PathBuf::from)
        .join("winui-sdk")
}

/// Package `name`, unpacked: downloaded and checked the first time.
fn package(name: &str) -> Result<PathBuf> {
    let known = PACKAGES.iter().find(|(p, _, _)| *p == name);
    let (_, version, sha256) = known.ok_or("unknown package")?;
    let root = work_dir();
    let dir = root.join(format!("{name}-{version}"));
    let whole = dir.join(".unpacked");
    if whole.exists() {
        return Ok(dir);
    }
    fs::create_dir_all(&dir)?;
    let file = root.join(format!("{name}-{version}.zip"));
    let url = format!(
        "https://api.nuget.org/v3-flatcontainer/microsoft.{name}/{version}/microsoft.{name}.{version}.nupkg"
    );
    run(Command::new("curl")
        .args(["--fail", "--silent", "--show-error", "--location"])
        .args(["--retry", "3", "--output"])
        .arg(&file)
        .arg(&url))?;
    let got = sha256_of(&file)?;
    if got != *sha256 {
        fs::remove_file(&file)?;
        return Err(format!("{url} has SHA-256 {got}, expected {sha256}").into());
    }
    // Windows' and macOS' tar read zip files; GNU's does not.
    if cfg!(target_os = "linux") {
        run(Command::new("unzip")
            .arg("-qo")
            .arg(&file)
            .arg("-d")
            .arg(&dir))?;
    } else {
        // By its path on Windows: another tar may come first in PATH.
        let system = std::env::var_os("SystemRoot").map(PathBuf::from);
        let tar = system.map_or_else(|| "tar".into(), |s| s.join("System32").join("tar.exe"));
        run(Command::new(tar).arg("-xf").arg(&file).arg("-C").arg(&dir))?;
    }
    fs::remove_file(&file)?;
    fs::write(&whole, sha256)?;
    Ok(dir)
}

fn run(command: &mut Command) -> Result<()> {
    let status = command.status()?;
    if !status.success() {
        return Err(format!("{command:?} failed: {status}").into());
    }
    Ok(())
}

fn sha256_of(path: &Path) -> Result<String> {
    let mut file = fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut part = vec![0; 1 << 16];
    loop {
        let n = file.read(&mut part)?;
        if n == 0 {
            break;
        }
        hash.update(&part[..n]);
    }
    let mut hex = String::new();
    for byte in hash.finalize() {
        write!(hex, "{byte:02x}")?;
    }
    Ok(hex)
}

/// A generator that knows Windows' metadata and the SDK's.
fn generator() -> Result<windows_bindgen::Bindgen> {
    let mut builder = windows_bindgen::builder();
    builder.input_default();
    for (name, _, _) in PACKAGES {
        let metadata = match name {
            "web.webview2" => package(name)?.join("lib/Microsoft.Web.WebView2.Core.winmd"),
            _ => package(name)?.join("metadata"),
        };
        // InteractiveExperiences keeps one set per version of Windows.
        let newest = metadata.join("10.0.18362.0");
        builder.input(if newest.is_dir() { newest } else { metadata });
    }
    Ok(builder)
}

/// Generate each line of the filter by itself: the generator stops at the
/// first name it does not know.
fn check() -> Result<()> {
    let filter = fs::read_to_string(crate_dir().join("filter.txt"))?;
    let scratch = std::env::temp_dir().join("aluminium-winui-check.rs");
    let mut wrong = 0;
    for line in filter.lines().map(str::trim) {
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        let mut one = generator()?;
        one.filter(line).output(&scratch);
        let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| one.write()));
        if made.is_err() {
            println!("wrong: {line}");
            wrong += 1;
        }
    }
    println!("{wrong} wrong");
    Ok(())
}

fn bindings() -> Result<()> {
    let output = crate_dir().join("src/bindings.rs");
    generator()?
        .filter_file(crate_dir().join("filter.txt"))
        .composes([
            "Microsoft.UI.Xaml.Application",
            "Microsoft.UI.Xaml.Controls.Panel",
            "Microsoft.UI.Xaml.Controls.Grid",
            "Microsoft.UI.Xaml.Controls.ComboBox",
            "Microsoft.UI.Xaml.Automation.Peers.AutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.FrameworkElementAutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.ButtonAutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.CheckBoxAutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.ComboBoxAutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.ComboBoxItemDataAutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.NumberBoxAutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.PasswordBoxAutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.RadioButtonAutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.RepeatButtonAutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.ScrollViewerAutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.SliderAutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.TextBoxAutomationPeer",
            "Microsoft.UI.Xaml.Automation.Peers.ToggleSwitchAutomationPeer",
        ])
        .implement("Microsoft.UI.Xaml.IApplicationOverrides")
        .implement("Microsoft.UI.Xaml.Markup.IXamlMetadataProvider")
        .implement("Microsoft.UI.Xaml.IUIElementOverrides")
        .implement("Microsoft.UI.Xaml.IFrameworkElementOverrides")
        .implement("Microsoft.UI.Xaml.Automation.Peers.IAutomationPeerOverrides")
        .implement("Microsoft.UI.Xaml.Automation.Peers.IItemsControlAutomationPeerOverrides")
        .implement("Microsoft.UI.Xaml.Automation.Provider.IInvokeProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.IToggleProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.ISelectionProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.ISelectionItemProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.IRangeValueProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.IValueProvider")
        .implement("Windows.Globalization.NumberFormatting.INumberFormatter2")
        .implement("Windows.Globalization.NumberFormatting.INumberParser")
        .output(&output)
        .write();
    println!(
        "{}: {} bytes",
        output.display(),
        fs::metadata(&output)?.len()
    );
    Ok(())
}

/// The attribute `name` of an XML tag.
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[at..].split('"').next()
}

/// The program's manifest: which file has which class, so that Windows finds
/// them beside the program with nothing registered.
fn manifest() -> Result<()> {
    let (text, count) = manifest_text(None)?;
    let output = crate_dir().join("runtime/app.manifest");
    fs::create_dir_all(crate_dir().join("runtime"))?;
    fs::write(&output, text)?;
    println!("{}: {count} classes", output.display());
    Ok(())
}

/// The manifest and how many classes it has. With `folder`, the DLLs in a
/// folder that is not the program's: Windows takes each from the folder the
/// runtime's own variable names when it loads it.
fn manifest_text(folder: Option<&[String]>) -> Result<(String, usize)> {
    let from = |file: &str| match folder {
        Some(_) => format!(" loadFrom=\"%MICROSOFT_WINDOWSAPPRUNTIME_BASE_DIRECTORY%{file}\""),
        None => String::new(),
    };
    let mut classes: Vec<(String, Vec<String>)> = Vec::new();
    for (name, _, _) in PACKAGES {
        let path = package(name)?.join("runtimes-framework/package.appxfragment");
        if !path.exists() {
            continue; // WinUI's fragment has the web view's classes.
        }
        let fragment = fs::read_to_string(path)?;
        for server in fragment.split("<InProcessServer>").skip(1) {
            let server = server.split("</InProcessServer>").next().unwrap_or("");
            let file = server
                .split("<Path>")
                .nth(1)
                .and_then(|s| s.split("</Path>").next())
                .ok_or("a server without a path")?;
            let ids: Vec<String> = server
                .split("<ActivatableClass ")
                .skip(1)
                .filter_map(|tag| {
                    let tag = format!(" {}", tag.split('>').next()?);
                    attribute(&tag, "ActivatableClassId").map(str::to_string)
                })
                .collect();
            classes.push((file.trim().to_string(), ids));
        }
    }
    let mut out = String::from(HEAD);
    for (file, ids) in &classes {
        writeln!(out, "  <asmv3:file name=\"{file}\"{}>", from(file))?;
        for id in ids {
            writeln!(
                out,
                "    <winrtv1:activatableClass name=\"{id}\" threadingModel=\"both\"/>"
            )?;
        }
        out.push_str("  </asmv3:file>\n");
    }
    for file in folder.unwrap_or_default() {
        if !classes.iter().any(|(f, _)| f.eq_ignore_ascii_case(file)) {
            writeln!(out, "  <asmv3:file name=\"{file}\"{}/>", from(file))?;
        }
    }
    out.push_str("</assembly>\n");
    Ok((out, classes.iter().map(|(_, ids)| ids.len()).sum()))
}

const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<!-- Written by `winui-sdk manifest` from the Windows App SDK's packages; do
     not edit. Tells Windows which file beside the program has which class. -->
<assembly manifestVersion="1.0" xmlns="urn:schemas-microsoft-com:asm.v1" xmlns:asmv3="urn:schemas-microsoft-com:asm.v3" xmlns:winrtv1="urn:schemas-microsoft-com:winrt.v1">
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/> <!-- Windows 10 and 11 -->
      <maxversiontested Id="10.0.26100.0"/>
    </application>
  </compatibility>
"#;

/// Whether the SDK's own rule for self-contained programs copies `file`.
fn is_runtime_file(file: &Path) -> bool {
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let extension = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    !NOT_NEEDED.iter().any(|n| n.eq_ignore_ascii_case(name))
        && ["dll", "mui", "png", "winmd", "xaml", "xbf", "pri"]
            .iter()
            .any(|e| e.eq_ignore_ascii_case(extension))
}

fn stage(dir: &Path, arch: &str, languages: &str) -> Result<()> {
    let wanted: Vec<&str> = languages.split(',').collect();
    let (mut files, mut bytes) = (0, 0);
    let mut dlls = Vec::new();
    for (name, _, _) in PACKAGES {
        let package = package(name)?;
        let native = package.join(match name {
            "web.webview2" => format!("runtimes/win-{arch}/native_uap"),
            _ => format!("runtimes-framework/win-{arch}/native"),
        });
        let mut folders = vec![native.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder)? {
                let path = entry?.path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let inside = path.strip_prefix(&native)?;
                let language = inside
                    .parent()
                    .and_then(Path::to_str)
                    .filter(|_| path.extension().is_some_and(|e| e == "mui"));
                let skip = language.is_some_and(|l| {
                    languages != "all" && !wanted.iter().any(|w| w.eq_ignore_ascii_case(l))
                });
                if skip || !is_runtime_file(&path) {
                    continue;
                }
                let to = dir.join(inside);
                fs::create_dir_all(to.parent().ok_or("no parent")?)?;
                bytes += fs::copy(&path, &to)?;
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("dll"))
                {
                    dlls.extend(inside.to_str().map(str::to_string));
                }
                files += 1;
            }
        }
        // The licence goes with the files.
        let (from, to) = match name {
            "web.webview2" => ("LICENSE.txt", "WebView2-license.txt"),
            _ => ("license.txt", "WindowsAppSDK-license.txt"),
        };
        fs::copy(package.join(from), dir.join(to))?;
    }
    // For a program in another folder (`RuntimeFolder`).
    fs::write(dir.join("runtime.manifest"), manifest_text(Some(&dlls))?.0)?;
    println!(
        "{}: {files} files, {bytes} bytes ({arch}, languages: {languages})",
        dir.display()
    );
    merge_resources(dir)
}

/// Merge the runtime's resource indexes into `resources.pri`, the only one
/// that is read beside a program that is not packaged. XAML does not start
/// without it: its styles are found through it. A self-contained build by
/// MSBuild makes the same file, named after the program.
fn merge_resources(dir: &Path) -> Result<()> {
    let mut parts: Vec<PathBuf> = fs::read_dir(dir)?
        .filter_map(|e| Some(e.ok()?.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "pri"))
        .filter(|p| p.file_name().is_some_and(|n| n != "resources.pri"))
        .collect();
    parts.sort();
    let work = work_dir().join("pri");
    let _ = fs::remove_dir_all(&work);
    fs::create_dir_all(&work)?;
    let mut list = String::new();
    for part in &parts {
        writeln!(list, "{}", std::path::absolute(part)?.display())?;
    }
    fs::write(work.join("parts.resfiles"), list)?;
    fs::write(work.join("priconfig.xml"), PRI_CONFIG)?;
    let tool = makepri()
        .ok_or("resources.pri needs makepri.exe, of the Windows SDK: run `stage` on Windows")?;
    let output = Command::new(tool)
        .current_dir(&work)
        .args([
            "new",
            "/pr",
            ".",
            "/cf",
            "priconfig.xml",
            "/in",
            "Aluminium",
            "/o",
            "/of",
        ])
        .arg(std::path::absolute(dir.join("resources.pri"))?)
        .output()?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stdout).into_owned();
        return Err(format!("makepri: {}: {said}", output.status).into());
    }
    println!("resources.pri, of {} parts", parts.len());
    Ok(())
}

/// The newest `makepri.exe` of the installed Windows SDKs.
fn makepri() -> Option<PathBuf> {
    let kits = PathBuf::from(std::env::var_os("ProgramFiles(x86)")?).join("Windows Kits/10/bin");
    let mut found: Vec<PathBuf> = fs::read_dir(kits)
        .ok()?
        .filter_map(|e| Some(e.ok()?.path().join("x64/makepri.exe")))
        .filter(|p| p.exists())
        .collect();
    found.sort();
    found.pop()
}

const PRI_CONFIG: &str = r#"<resources targetOsVersion="10.0.0" majorVersion="1">
  <index root="\" startIndexAt="parts.resfiles">
    <default>
      <qualifier name="Language" value="en-US"/>
      <qualifier name="Contrast" value="standard"/>
      <qualifier name="Scale" value="200"/>
      <qualifier name="HomeRegion" value="001"/>
      <qualifier name="TargetSize" value="256"/>
      <qualifier name="LayoutDirection" value="LTR"/>
      <qualifier name="DXFeatureLevel" value="DX9"/>
      <qualifier name="Configuration" value=""/>
      <qualifier name="AlternateForm" value=""/>
      <qualifier name="Platform" value="UAP"/>
    </default>
    <indexer-config type="PRI"/>
    <indexer-config type="RESFILES" qualifierDelimiter="."/>
  </index>
</resources>
"#;
