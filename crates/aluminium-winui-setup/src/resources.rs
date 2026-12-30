//! `resources.pri`, the one index of resources that is read beside a program
//! without an installer: XAML's styles, texts and pictures are found through
//! it. Microsoft's packages have it in parts, one a package, and a build
//! merges them with `makepri.exe` of the Windows SDK.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::fetch::said;
use crate::{Error, Result};

/// The newest `makepri.exe` of the Windows SDKs that are installed.
pub(crate) fn makepri() -> Result<PathBuf> {
    if cfg!(not(windows)) {
        return Err(Error::ResourcesNeedWindows);
    }
    let kits = ["WindowsSdkDir", "ProgramFiles(x86)", "ProgramFiles"];
    let kits = kits.into_iter().filter_map(|name| {
        let folder = PathBuf::from(std::env::var_os(name)?);
        Some(match name {
            "WindowsSdkDir" => folder,
            _ => folder.join("Windows Kits").join("10"),
        })
    });
    let mut searched = Vec::new();
    for kit in kits {
        let tools = kit.join("bin");
        if let Some(found) = newest(&tools) {
            return Ok(found);
        }
        searched.push(tools);
    }
    Err(Error::NoWindowsSdk(searched))
}

fn newest(tools: &Path) -> Option<PathBuf> {
    let host = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    // Windows on Arm runs the others too.
    ["x64", "x86"]
        .iter()
        .fold(newest_for(tools, host), |found, other| {
            found.or_else(|| newest_for(tools, other))
        })
}

fn newest_for(tools: &Path, processor: &str) -> Option<PathBuf> {
    let versions = fs::read_dir(tools).ok()?.flatten();
    versions
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let version: Vec<u32> = name.split('.').map_while(|n| n.parse().ok()).collect();
            let tool = entry.path().join(processor).join("makepri.exe");
            tool.is_file().then_some((version, tool))
        })
        .max()
        .map(|(_, tool)| tool)
}

/// The merged index of `parts`.
pub(crate) fn merge(makepri: &Path, parts: &[PathBuf]) -> Result<Vec<u8>> {
    let work = std::env::temp_dir().join(format!("aluminium-winui-pri-{}", std::process::id()));
    let _ = fs::remove_dir_all(&work);
    let merged = merge_in(&work, makepri, parts);
    let _ = fs::remove_dir_all(&work);
    merged
}

fn merge_in(work: &Path, makepri: &Path, parts: &[PathBuf]) -> Result<Vec<u8>> {
    let failed = |path: &Path| {
        let path = path.to_path_buf();
        move |error| Error::File(path, error)
    };
    fs::create_dir_all(work).map_err(failed(work))?;
    // By their names, in one order, so that the result depends on nothing
    // of this computer.
    let mut names: Vec<&str> = Vec::new();
    for part in parts {
        let name = part.file_name().and_then(|n| n.to_str());
        let name = name.expect("a name from pin/files.txt");
        fs::copy(part, work.join(name)).map_err(failed(part))?;
        names.push(name);
    }
    names.sort_unstable();
    let write = |name: &str, text: &str| {
        let file = work.join(name);
        fs::write(&file, text).map_err(failed(&file))
    };
    write("parts.resfiles", &(names.join("\r\n") + "\r\n"))?;
    write("priconfig.xml", CONFIG)?;
    let output = Command::new(makepri)
        .current_dir(work)
        .args(["new", "/pr", ".", "/cf", "priconfig.xml"])
        .args(["/in", "Aluminium", "/of", "merged.pri", "/o"])
        .output()
        .map_err(failed(makepri))?;
    if !output.status.success() {
        let why = format!("{}: {}", output.status, said(&output.stdout));
        return Err(Error::Makepri(why));
    }
    let merged = work.join("merged.pri");
    fs::read(&merged).map_err(failed(&merged))
}

/// What MSBuild writes for the parts of a self-contained program.
const CONFIG: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<resources targetOsVersion="10.0.0" majorVersion="1">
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;

    #[test]
    fn the_newest_sdk_is_taken_and_a_tool_for_this_processor_first() {
        let folder = Scratch::new();
        let put = |path: &str| {
            let tool = folder.join(path).join("makepri.exe");
            fs::create_dir_all(tool.parent().unwrap()).unwrap();
            fs::write(&tool, "").unwrap();
            tool
        };
        assert_eq!(newest_for(&folder, "x64"), None);
        put("10.0.9999.0/x64");
        let new = put("10.0.26100.0/x64");
        put("10.0.26100.0/x86");
        fs::create_dir_all(folder.join("10.0.30000.0/x64")).unwrap();
        assert_eq!(newest_for(&folder, "x64"), Some(new));
        assert_eq!(newest_for(&folder, "arm64"), None);
        assert!(newest(&folder).is_some());
    }

    #[test]
    #[cfg(not(windows))]
    fn elsewhere_the_error_says_where_it_can_be_made() {
        let error = makepri().unwrap_err().to_string();
        assert!(
            error.contains("resources.pri") && error.contains("Windows"),
            "{error}"
        );
    }
}
