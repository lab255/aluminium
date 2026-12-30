//! The program's manifest: which file beside it has which of WinUI's
//! classes, so that Windows finds them with nothing installed or registered.
//!
//! A program has one manifest, so WinUI's part goes into the app's own.
//! Microsoft's build does the same with `mt.exe`.

use std::fmt::Write as _;

use crate::xml::{escape, parts, unescape, Part};

/// The manifest of an app that has none of its own.
const PLAIN: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
</assembly>
"#;

/// A program whose manifest does not name Windows 10 is run as one written
/// for Windows Vista.
const WINDOWS_10: &str = r#"  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
"#;

/// Task dialogs need it: without it a program that has one does not start
/// (0xc0000139).
const COMMON_CONTROLS: &str = r#"  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
"#;

/// XAML draws at each monitor's scaling.
const SCALING: &str = r#"  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
"#;

/// A DLL and the classes it has.
#[derive(Debug, PartialEq)]
pub(crate) struct Server {
    pub file: String,
    pub classes: Vec<String>,
}

/// The DLLs and classes in a package's `package.appxfragment`.
///
/// Its other entries are `ProxyStub`s, for calls between processes.
/// Microsoft's rules leave out the one the pin's packages have (push
/// notifications); that a new pin has no other is what the comparison with
/// MSBuild's manifest finds.
pub(crate) fn servers(fragment: &str) -> Vec<Server> {
    let mut found: Vec<Server> = Vec::new();
    let (mut inside, mut path) = (false, false);
    for part in parts(fragment) {
        match part {
            Part::Open(tag) => {
                match (tag.name, tag.attribute("ActivatableClassId")) {
                    ("InProcessServer", _) => {
                        inside = true;
                        found.push(Server {
                            file: String::new(),
                            classes: Vec::new(),
                        });
                    }
                    ("ProxyStub", _) => inside = false,
                    ("ActivatableClass", Some(class)) if inside => {
                        found.last_mut().expect("inside one").classes.push(class);
                    }
                    _ => {}
                }
                path = inside && tag.name == "Path";
            }
            Part::Text(text) if path => {
                found.last_mut().expect("inside one").file = unescape(text);
                path = false;
            }
            _ => {}
        }
    }
    found
}

/// `app`, or a plain manifest, with the classes of `servers`; and with what
/// WinUI and Aluminium's windows need where the app says nothing of its own:
/// Windows 10, the common controls version 6 and scaling for each monitor.
pub(crate) fn merge(app: Option<&str>, servers: &[Server]) -> Result<String, String> {
    let app = app.unwrap_or(PLAIN).trim_start_matches('\u{feff}');
    let end = app
        .rfind("</")
        .filter(|at| {
            let name = app[at + 2..].trim_end().trim_end_matches('>').trim_end();
            name == "assembly" || name.ends_with(":assembly")
        })
        .ok_or("it does not end with </assembly>")?;
    let mut has = Has::default();
    for part in parts(app) {
        if let Part::Open(tag) = part {
            let name = tag.attribute("name").unwrap_or_default();
            match tag.name {
                "supportedOS" => has.windows = true,
                "dpiAware" | "dpiAwareness" => has.scaling = true,
                "assemblyIdentity" => has.controls |= name == "Microsoft.Windows.Common-Controls",
                "activatableClass" => has.classes.push(name),
                _ => {}
            }
        }
    }

    // An app may write its manifest with a prefix for asm.v1. Then a name
    // without one is in no namespace, and these need theirs.
    let mut out = app[..end].to_string();
    if !out.ends_with('\n') {
        out.push('\n');
    }
    if !has.windows {
        out.push_str(WINDOWS_10);
    }
    if !has.controls {
        out.push_str(&COMMON_CONTROLS.replacen(
            "<dependency>",
            "<dependency xmlns=\"urn:schemas-microsoft-com:asm.v1\">",
            1,
        ));
    }
    if !has.scaling {
        out.push_str(SCALING);
    }
    for server in servers {
        // One that is there already, from an earlier run over this manifest.
        let new = |class: &&String| !has.classes.contains(class);
        let mut classes = server.classes.iter().filter(new).peekable();
        if classes.peek().is_none() {
            continue;
        }
        let _ = writeln!(
            out,
            "  <asmv3:file xmlns:asmv3=\"urn:schemas-microsoft-com:asm.v3\" \
             xmlns:winrtv1=\"urn:schemas-microsoft-com:winrt.v1\" name=\"{}\">",
            escape(&server.file)
        );
        for class in classes {
            let _ = writeln!(
                out,
                "    <winrtv1:activatableClass name=\"{}\" threadingModel=\"both\"/>",
                escape(class)
            );
        }
        out.push_str("  </asmv3:file>\n");
    }
    out.push_str(&app[end..]);
    Ok(out)
}

#[derive(Default)]
struct Has {
    windows: bool,
    controls: bool,
    scaling: bool,
    classes: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAGMENT: &str = r#"<Fragment><Extensions>
        <Extension Category="windows.activatableClass.inProcessServer">
          <InProcessServer><Path>A.dll</Path>
            <ActivatableClass ActivatableClassId="A.One" ThreadingModel="both" />
            <ActivatableClass ActivatableClassId="A.Two" ThreadingModel="both" />
          </InProcessServer></Extension>
        <Extension Category="windows.activatableClass.proxyStub">
          <ProxyStub ClassId="71"><Path>P.dll</Path><Interface Name="I" InterfaceId="2" /></ProxyStub>
        </Extension>
        <Extension><InProcessServer><Path>B.dll</Path>
          <ActivatableClass ActivatableClassId="B.One"/></InProcessServer></Extension>
      </Extensions></Fragment>"#;

    fn count(text: &str, what: &str) -> usize {
        text.matches(what).count()
    }

    #[test]
    fn classes_are_read_by_dll_and_a_stub_is_none() {
        let server = |file: &str, classes: &[&str]| Server {
            file: file.into(),
            classes: classes.iter().map(|c| c.to_string()).collect(),
        };
        assert_eq!(
            servers(FRAGMENT),
            [
                server("A.dll", &["A.One", "A.Two"]),
                server("B.dll", &["B.One"])
            ]
        );
    }

    #[test]
    fn an_app_without_a_manifest_gets_all_it_needs() {
        let made = merge(None, &servers(FRAGMENT)).unwrap();
        for (what, times) in [
            ("{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}", 1),
            ("Microsoft.Windows.Common-Controls", 1),
            (">PerMonitorV2<", 1),
            ("<winrtv1:activatableClass ", 3),
            ("</assembly>", 1),
        ] {
            assert_eq!(count(&made, what), times, "{what}: {made}");
        }
    }

    #[test]
    fn what_the_app_says_stays_and_is_not_said_twice() {
        let app = include_str!("../../alu/alu.manifest");
        let made = merge(Some(app), &servers(FRAGMENT)).unwrap();
        assert!(made.starts_with(app.trim_end().trim_end_matches("</assembly>")));
        for what in [
            "Microsoft.Windows.Common-Controls",
            "<supportedOS Id=\"{8e0f",
        ] {
            assert_eq!(count(&made, what), 1, "{what}");
        }
        assert_eq!(count(&made, "<dpiAwareness"), 1);

        let own = "<assembly xmlns='urn:schemas-microsoft-com:asm.v1' manifestVersion='1.0'>\
                   <application><windowsSettings><dpiAware>false</dpiAware></windowsSettings>\
                   </application></assembly>";
        let made = merge(Some(own), &[]).unwrap();
        assert!(
            !made.contains("PerMonitorV2"),
            "the app's choice holds: {made}"
        );
    }

    /// `alu winui stage` may meet a program that `build.rs` prepared.
    #[test]
    fn merging_again_changes_nothing() {
        let once = merge(None, &servers(FRAGMENT)).unwrap();
        assert_eq!(merge(Some(&once), &servers(FRAGMENT)).unwrap(), once);
    }

    #[test]
    fn a_commented_setting_does_not_count() {
        let app = "<assembly><!-- <dpiAwareness/> <supportedOS/> --></assembly>";
        let made = merge(Some(app), &[]).unwrap();
        assert!(made.contains(">PerMonitorV2<") && made.contains("{8e0f7a12"));
    }

    #[test]
    fn a_prefixed_manifest_is_fine_and_another_file_is_not() {
        let app =
            "\u{feff}<v1:assembly xmlns:v1='urn:schemas-microsoft-com:asm.v1'></v1:assembly >\n";
        let made = merge(Some(app), &servers(FRAGMENT)).unwrap();
        assert!(made.ends_with("</v1:assembly >\n") && made.contains("A.Two"));
        assert!(merge(Some("<html></html>"), &[]).is_err());
        assert!(merge(Some(""), &[]).is_err());
    }
}
