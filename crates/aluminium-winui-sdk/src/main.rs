//! The Windows App SDK, for `aluminium-winui`'s bindings and for a program
//! that shows WinUI controls. The packages are those of `aluminium-winui-setup`,
//! which fetches them from nuget.org and checks them. They stay in `target/`.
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
use std::path::{Path, PathBuf};

use aluminium_winui_setup::{packages, Arch, Languages, Setup, Staged};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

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

fn setup() -> Setup {
    let setup = Setup::new().accept_microsoft_licence();
    setup.cache(work_dir().join("cache"))
}

/// All of package `name`, unpacked: downloaded and checked the first time.
fn package(name: &str) -> Result<PathBuf> {
    let package = packages().find(|p| p.name == name);
    let package = package.ok_or("unknown package")?;
    let dir = work_dir().join(format!("{name}-{}", package.version));
    let whole = dir.join(".unpacked");
    if !whole.exists() {
        setup().unpack(&package, &dir)?;
        fs::write(&whole, package.sha512)?;
    }
    Ok(dir.join("package"))
}

/// A generator that knows Windows' metadata and the SDK's.
fn generator() -> Result<windows_bindgen::Bindgen> {
    let mut builder = windows_bindgen::builder();
    builder.input_default();
    // The same for both processors.
    for entry in fs::read_dir(package("Microsoft.WindowsAppSDK.Runtime")?.join("win-x64"))? {
        let file = entry?.path();
        if file.extension().is_some_and(|e| e == "winmd") {
            builder.input(file);
        }
    }
    let web = package("Microsoft.Web.WebView2")?;
    builder.input(web.join("lib/Microsoft.Web.WebView2.Core.winmd"));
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
            "Microsoft.UI.Xaml.Automation.Peers.ProgressBarAutomationPeer",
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
        .implement("Microsoft.UI.Xaml.Automation.Provider.IScrollProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.IScrollItemProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.IGridProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.IGridItemProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.ITableProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.ITableItemProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.IItemContainerProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.IVirtualizedItemProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.ITextProvider")
        .implement("Microsoft.UI.Xaml.Automation.Provider.ITextRangeProvider")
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

/// The program's manifest: which file has which class, so that Windows finds
/// them beside the program with nothing registered.
fn manifest() -> Result<()> {
    let folder = work_dir().join("for-manifest");
    setup().for_host().stage(&folder, Arch::X64)?;
    let text = fs::read_to_string(folder.join(MANIFEST))?;
    let output = crate_dir().join("runtime/app.manifest");
    fs::create_dir_all(crate_dir().join("runtime"))?;
    fs::write(&output, format!("{HEAD}{}</assembly>\n", files_in(&text)))?;
    let count = text.matches("activatableClass name=").count();
    println!("{}: {count} classes", output.display());
    Ok(())
}

/// What a stage for a host has beside the runtime.
const MANIFEST: &str = "runtime.manifest";
/// Ours beside it, for the programs in `examples/` of the preview.
const PROBES: &str = "probe.manifest";

/// The elements of a manifest that `aluminium-winui-setup` wrote which say
/// what DLL has which class, with the prefixes of [`HEAD`].
fn files_in(manifest: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in manifest.lines() {
        inside |= line.trim_start().starts_with("<asmv3:file ");
        if inside {
            let (start, rest) = match line.split_once(" xmlns:asmv3=") {
                // `<asmv3:file xmlns:asmv3="…" xmlns:winrtv1="…" name="…">`
                Some((start, rest)) => (start, rest.split_once(" name=").map(|(_, n)| n)),
                None => (line, None),
            };
            match rest {
                Some(name) => writeln!(out, "{start} name={name}").unwrap(),
                None => writeln!(out, "{start}").unwrap(),
            }
        }
        inside &= !line.trim_start().starts_with("</asmv3:file>");
    }
    out
}

/// The manifest for a program in another folder (`RuntimeFolder`): Windows
/// takes each DLL from the folder the runtime's own variable names when it
/// loads it. Every DLL is in it, not only those with classes.
fn manifest_elsewhere(staged: &Staged) -> Result<String> {
    let text = fs::read_to_string(staged.folder.join(MANIFEST))?;
    let mut files = files_in(&text);
    for dll in staged.paths.iter().filter(|p| p.ends_with(".dll")) {
        let from = format!("loadFrom=\"%MICROSOFT_WINDOWSAPPRUNTIME_BASE_DIRECTORY%{dll}\"");
        let named = format!(" name=\"{}\">", dll.to_lowercase());
        match files.to_lowercase().find(&named) {
            Some(at) => files.insert_str(at + named.len() - 1, &format!(" {from}")),
            None => writeln!(files, "  <asmv3:file name=\"{dll}\" {from}/>")?,
        }
    }
    Ok(format!("{HEAD}{files}</assembly>\n"))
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

fn stage(dir: &Path, arch: &str, languages: &str) -> Result<()> {
    let arch = Arch::named(arch).ok_or("x64 or arm64")?;
    let languages = match languages {
        "all" => Languages::All,
        some => Languages::Only(some.split(',').map(String::from).collect()),
    };
    let staged = setup().languages(languages).for_host().stage(dir, arch)?;
    fs::write(dir.join(PROBES), manifest_elsewhere(&staged)?)?;
    println!(
        "{}: {} files, {} bytes ({})",
        dir.display(),
        staged.paths.len(),
        staged.bytes,
        arch.name()
    );
    Ok(())
}
