//! The program's manifest: which file beside it has which of WinUI's
//! classes, so that Windows finds them with nothing installed or registered.
//!
//! A program has one manifest, so WinUI's part goes into the app's own.
//! Microsoft's build does the same with `mt.exe`. What the app says stays as
//! it is written. What cannot go together with WinUI's part is an error:
//! nothing is dropped without a word.

use std::fmt::Write as _;

use roxmltree::{Document, Node};

use crate::pin::Arch;

pub(crate) const V1: &str = "urn:schemas-microsoft-com:asm.v1";
pub(crate) const V3: &str = "urn:schemas-microsoft-com:asm.v3";
pub(crate) const WINRT: &str = "urn:schemas-microsoft-com:winrt.v1";
const COMPATIBILITY: &str = "urn:schemas-microsoft-com:compatibility.v1";
const SETTINGS_2005: &str = "http://schemas.microsoft.com/SMI/2005/WindowsSettings";
const SETTINGS_2016: &str = "http://schemas.microsoft.com/SMI/2016/WindowsSettings";
/// Of `package.appxfragment`.
const FRAGMENT: &str = "http://schemas.microsoft.com/appx/manifest/foundation/windows10";

/// The manifest of an app that has none of its own.
const PLAIN: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
</assembly>
"#;

const WINDOWS_10: &str = "{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}";

/// A program whose manifest does not name Windows 10 is run as one written
/// for Windows Vista.
const FOR_WINDOWS_10: &str = r#"  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
"#;

/// Task dialogs need it: without it a program that has one does not start
/// (0xc0000139). An app may write its manifest with a prefix for asm.v1; then
/// a name without one is in no namespace, so this says its own.
const COMMON_CONTROLS: &str = r#"  <dependency xmlns="urn:schemas-microsoft-com:asm.v1">
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
"#;

/// XAML draws at each monitor's scaling.
const SCALING: &str = r#"      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
"#;

/// A DLL and the classes it has, each with its threading model.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Server {
    pub file: String,
    pub classes: Vec<(String, String)>,
}

/// The text of a manifest. Windows takes other encodings too; they are
/// refused here, and never taken for no manifest.
pub(crate) fn text(bytes: &[u8]) -> Result<String, String> {
    const ONLY: &str = "Aluminium reads manifests in UTF-8 only";
    let text = String::from_utf8(bytes.to_vec()).map_err(|_| format!("it is not UTF-8. {ONLY}"))?;
    if text.contains('\0') {
        return Err(format!("it is UTF-16. {ONLY}"));
    }
    let text = text.trim_start_matches('\u{feff}');
    // `<?xml version="1.0" encoding="..."?>`
    let declared = text.strip_prefix("<?xml").and_then(|t| t.split_once("?>"));
    let encoding = declared.and_then(|(d, _)| d.split_once("encoding"));
    if let Some((_, value)) = encoding {
        let value = value.trim_matches(|c: char| c.is_whitespace() || c == '=');
        let quote = value.chars().next().unwrap_or(' ');
        let name = value.split(quote).nth(1).unwrap_or_default();
        if !["utf-8", "us-ascii"].contains(&name.to_ascii_lowercase().as_str()) {
            return Err(format!("it says that it is in {name}. {ONLY}"));
        }
    }
    Ok(text.to_string())
}

fn document(text: &str) -> Result<Document<'_>, String> {
    Document::parse(text).map_err(|error| format!("it is not well-formed XML: {error}"))
}

pub(crate) fn is(node: Node<'_, '_>, namespace: &str, name: &str) -> bool {
    node.is_element()
        && node.tag_name().name() == name
        && node.tag_name().namespace() == Some(namespace)
}

/// The DLLs and classes in a package's `package.appxfragment`.
///
/// Its other entries are `ProxyStub`s, for calls between processes.
/// Microsoft's rules leave out the one the pin's packages have (push
/// notifications); that a new pin has no other is what the comparison with
/// MSBuild's manifest finds.
pub(crate) fn servers(fragment: &str) -> Result<Vec<Server>, String> {
    let fragment = document(fragment)?;
    let servers = fragment
        .descendants()
        .filter(|n| is(*n, FRAGMENT, "InProcessServer"));
    let server = |node: Node<'_, '_>| {
        let path = node.children().find(|n| is(*n, FRAGMENT, "Path"))?;
        let classes = node
            .children()
            .filter(|n| is(*n, FRAGMENT, "ActivatableClass"));
        let class = |n: Node<'_, '_>| {
            let name = n.attribute("ActivatableClassId")?;
            Some((name.to_string(), n.attribute("ThreadingModel")?.to_string()))
        };
        Some(Server {
            file: path.text()?.trim().to_string(),
            classes: classes.map(class).collect::<Option<_>>()?,
        })
    };
    servers
        .map(|node| server(node).ok_or_else(|| "a class of it has no name, DLL or model".into()))
        .collect()
}

/// `app`, or a plain manifest, with the classes of `servers`; and with what
/// WinUI and Aluminium's windows need where the app says nothing of its own:
/// Windows 10, the common controls version 6 and scaling for each monitor.
pub(crate) fn merge(app: Option<&str>, servers: &[Server], arch: Arch) -> Result<String, String> {
    let app = app.unwrap_or(PLAIN);
    let parsed = document(app)?;
    let root = parsed.root_element();
    if !is(root, V1, "assembly") {
        return Err(format!("its outer element is no <assembly> of {V1}"));
    }

    let mut new = String::new();
    if !names_windows_10(root)? {
        new.push_str(FOR_WINDOWS_10);
    }
    if !has_common_controls(root, arch)? {
        new.push_str(COMMON_CONTROLS);
    }
    // Into the app's own block of settings: Windows expects one.
    let mut inside = None;
    if !has_scaling(root) {
        let block =
            format!("    <windowsSettings xmlns=\"{V3}\">\n{SCALING}    </windowsSettings>\n");
        let applications = || root.children().filter(|n| is(*n, V3, "application"));
        let settings = applications().flat_map(|a| a.children());
        inside = match settings.into_iter().find(|n| is_settings(*n)) {
            Some(settings) => Some((settings, SCALING.to_string())),
            None => applications().next().map(|a| (a, block.clone())),
        };
        if inside.is_none() {
            new.push_str(&format!(
                "  <application xmlns=\"{V3}\">\n{block}  </application>\n"
            ));
        }
    }
    let own = own_servers(root);
    for server in servers {
        if has_server(&own, server)? {
            continue;
        }
        let _ = writeln!(
            new,
            "  <asmv3:file xmlns:asmv3=\"{V3}\" xmlns:winrtv1=\"{WINRT}\" name=\"{}\">",
            escape(&server.file)
        );
        for (class, model) in &server.classes {
            let _ = writeln!(
                new,
                "    <winrtv1:activatableClass name=\"{}\" threadingModel=\"{}\"/>",
                escape(class),
                escape(model)
            );
        }
        new.push_str("  </asmv3:file>\n");
    }

    // The rest stays as the app wrote it. From the back, so that the places
    // of what comes before hold.
    let mut out = app.to_string();
    append(&mut out, root, &new);
    if let Some((node, new)) = inside {
        append(&mut out, node, &new);
    }
    // What was put together is read once more, as Windows will.
    document(&out).map_err(|why| format!("with WinUI's classes {why}"))?;
    Ok(out)
}

/// Put `new` before the end of the element `node` of `text`, which may be
/// written as an empty one.
fn append(text: &mut String, node: Node<'_, '_>, new: &str) {
    if new.is_empty() {
        return;
    }
    let range = node.range();
    let element = &text[range.clone()];
    let (range, new) = match element.strip_suffix("/>").filter(|_| !node.has_children()) {
        Some(open) => {
            let name = open[1..].split(|c: char| c.is_whitespace()).next();
            let close = format!(">\n{new}</{}>", name.unwrap_or_default());
            (range.start + open.trim_end().len()..range.end, close)
        }
        None => {
            let end = range.start + element.rfind("</").expect("an element that ends");
            // On lines of its own, before the space the end stands after.
            let start = text[..end].trim_end_matches([' ', '\t']).len();
            match text[..start].ends_with('\n') {
                true => (start..start, new.to_string()),
                false => (end..end, format!("\n{new}")),
            }
        }
    };
    text.replace_range(range, &new);
}

/// Whether the elements around `node` are these, from the inside out, the
/// last one being the outermost.
fn within(node: Node<'_, '_>, around: &[(&[&str], &str)]) -> bool {
    let mut above = node.ancestors().skip(1).filter(|n| n.is_element());
    let all = around.iter().all(|(namespaces, name)| {
        above
            .next()
            .is_some_and(|n| namespaces.iter().any(|namespace| is(n, namespace, name)))
    });
    all && above.next().is_none()
}

const ASSEMBLY: (&[&str], &str) = (&[V1], "assembly");

fn names_windows_10(root: Node<'_, '_>) -> Result<bool, String> {
    const HERE: &[&str] = &[COMPATIBILITY];
    let mut named = root.descendants().filter(|n| {
        is(*n, COMPATIBILITY, "supportedOS")
            && within(
                *n,
                &[(HERE, "application"), (HERE, "compatibility"), ASSEMBLY],
            )
    });
    let mut any = false;
    let ten = named.any(|n| {
        any = true;
        n.attribute("Id")
            .is_some_and(|id| id.trim().eq_ignore_ascii_case(WINDOWS_10))
    });
    if any && !ten {
        return Err(format!(
            "it names the versions of Windows it supports, and not Windows 10, which WinUI needs: \
             add <supportedOS Id=\"{WINDOWS_10}\"/>"
        ));
    }
    Ok(ten)
}

fn has_common_controls(root: Node<'_, '_>, arch: Arch) -> Result<bool, String> {
    let mut found = false;
    let controls = root.descendants().filter(|n| {
        is(*n, V1, "assemblyIdentity")
            && within(
                *n,
                &[
                    (&[V1], "dependentAssembly"),
                    (&[V1], "dependency"),
                    ASSEMBLY,
                ],
            )
            && n.attribute("name")
                .is_some_and(|n| n.eq_ignore_ascii_case("Microsoft.Windows.Common-Controls"))
    });
    for node in controls {
        let says = |name: &str| {
            node.attribute(name)
                .unwrap_or_default()
                .to_ascii_lowercase()
        };
        let processor = match arch {
            Arch::X64 => "amd64",
            Arch::Arm64 => "arm64",
        };
        if says("type") != "win32"
            || says("version") != "6.0.0.0"
            || says("publicKeyToken") != "6595b64144ccf1df"
            || !["*", processor].contains(&says("processorArchitecture").as_str())
            || !["*", ""].contains(&says("language").as_str())
        {
            return Err(format!(
                "it asks for other common controls than version 6.0.0.0, which WinUI needs: type {:?}, \
                 version {:?}, processorArchitecture {:?}, publicKeyToken {:?}, language {:?}",
                says("type"),
                says("version"),
                says("processorArchitecture"),
                says("publicKeyToken"),
                says("language")
            ));
        }
        found = true;
    }
    Ok(found)
}

const SETTINGS: &[&str] = &[V3, SETTINGS_2005, SETTINGS_2016];

fn is_settings(node: Node<'_, '_>) -> bool {
    SETTINGS.iter().any(|n| is(node, n, "windowsSettings"))
}

fn has_scaling(root: Node<'_, '_>) -> bool {
    root.descendants().any(|n| {
        (is(n, SETTINGS_2005, "dpiAware") || is(n, SETTINGS_2016, "dpiAwareness"))
            && within(
                n,
                &[
                    (SETTINGS, "windowsSettings"),
                    (&[V3], "application"),
                    ASSEMBLY,
                ],
            )
    })
}

/// The files the app's manifest names, with the classes it gives them.
fn own_servers(root: Node<'_, '_>) -> Vec<Server> {
    let files = root
        .children()
        .filter(|n| is(*n, V1, "file") || is(*n, V3, "file"));
    let class = |n: Node<'_, '_>| {
        let says = |name| n.attribute(name).unwrap_or_default().to_string();
        (says("name"), says("threadingModel"))
    };
    files
        .map(|file| Server {
            file: file.attribute("name").unwrap_or_default().to_string(),
            classes: file
                .children()
                .filter(|n| is(*n, WINRT, "activatableClass"))
                .map(class)
                .collect(),
        })
        .collect()
}

/// Whether the app's manifest has all of `server` already, from an earlier
/// run over it. With a part of it, or with a class of it elsewhere, Windows
/// would load the wrong thing or refuse the program.
fn has_server(own: &[Server], server: &Server) -> Result<bool, String> {
    for (class, model) in &server.classes {
        let other = own.iter().find_map(|o| {
            let (_, own_model) = o.classes.iter().find(|(name, _)| name == class)?;
            let same = o.file.eq_ignore_ascii_case(&server.file) && own_model == model;
            (!same).then_some((&o.file, own_model))
        });
        if let Some((file, own_model)) = other {
            return Err(format!(
                "it has the class {class} from {file} (threading model {own_model:?}), and WinUI \
                 has it from {} ({model:?})",
                server.file
            ));
        }
    }
    let mut same_file = own
        .iter()
        .filter(|o| o.file.eq_ignore_ascii_case(&server.file));
    let Some(file) = same_file.next() else {
        return Ok(false);
    };
    let sorted = |classes: &[(String, String)]| {
        let mut classes = classes.to_vec();
        classes.sort();
        classes
    };
    if same_file.next().is_some() || sorted(&file.classes) != sorted(&server.classes) {
        return Err(format!(
            "it names {} already, with other classes than this version of WinUI has in it: take \
             WinUI's part out of it",
            server.file
        ));
    }
    Ok(true)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOME: &str = r#"<Fragment xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10"><Extensions>
        <Extension Category="windows.activatableClass.inProcessServer">
          <InProcessServer><Path>A.dll</Path>
            <ActivatableClass ActivatableClassId="A.One" ThreadingModel="both" />
            <ActivatableClass ActivatableClassId="A.Two" ThreadingModel="STA" />
          </InProcessServer></Extension>
        <Extension Category="windows.activatableClass.proxyStub">
          <ProxyStub ClassId="71"><Path>P.dll</Path><Interface Name="I" InterfaceId="2" /></ProxyStub>
        </Extension>
        <Extension><InProcessServer><Path>B.dll</Path>
          <ActivatableClass ActivatableClassId="B.One" ThreadingModel="both"/></InProcessServer></Extension>
      </Extensions></Fragment>"#;

    /// An app's own, with everything WinUI needs and more.
    const OWN: &str = include_str!("../tests/reference/app.manifest");

    fn some() -> Vec<Server> {
        servers(SOME).unwrap()
    }

    fn with(app: &str) -> Result<String, String> {
        merge(Some(app), &some(), Arch::X64)
    }

    fn app(inside: &str) -> String {
        format!("<assembly xmlns='{V1}' manifestVersion='1.0'>{inside}</assembly>")
    }

    fn count(text: &str, what: &str) -> usize {
        text.matches(what).count()
    }

    /// How often the parts that every program needs are in `made`.
    fn parts(made: &str) -> [usize; 4] {
        [
            WINDOWS_10,
            "Microsoft.Windows.Common-Controls",
            ">PerMonitorV2<",
            "<winrtv1:activatableClass ",
        ]
        .map(|what| count(made, what))
    }

    #[test]
    fn classes_are_read_by_dll_and_a_stub_is_none() {
        let server = |file: &str, classes: &[(&str, &str)]| Server {
            file: file.into(),
            classes: classes
                .iter()
                .map(|(c, m)| (c.to_string(), m.to_string()))
                .collect(),
        };
        assert_eq!(
            some(),
            [
                server("A.dll", &[("A.One", "both"), ("A.Two", "STA")]),
                server("B.dll", &[("B.One", "both")])
            ]
        );
        assert!(servers(&SOME.replace("ThreadingModel=\"STA\"", "")).is_err());
        assert!(servers("<Fragment>").is_err());
    }

    #[test]
    fn an_app_without_a_manifest_gets_all_it_needs() {
        let made = merge(None, &some(), Arch::X64).unwrap();
        assert_eq!(parts(&made), [1, 1, 1, 3], "{made}");
        assert!(made.contains("name=\"A.Two\" threadingModel=\"STA\""));
    }

    #[test]
    fn what_the_app_says_stays_and_is_not_said_twice() {
        let made = with(OWN).unwrap();
        assert!(made.starts_with(OWN.trim_end().trim_end_matches("</assembly>")));
        assert_eq!(parts(&made), [1, 1, 1, 3], "{made}");

        let own = app(&format!(
            "<application xmlns='{V3}'><windowsSettings><dpiAware xmlns='{SETTINGS_2005}'>false\
             </dpiAware></windowsSettings></application>"
        ));
        let made = with(&own).unwrap();
        assert_eq!(parts(&made), [1, 1, 0, 3], "the app's choice holds: {made}");
    }

    /// One block of settings, the app's, however it is written.
    #[test]
    fn scaling_goes_into_the_apps_own_settings() {
        const LONG: &str = "<longPathAware xmlns='http://schemas.microsoft.com/SMI/2016/\
            WindowsSettings'>true</longPathAware>";
        for (settings, long) in [
            (format!("<windowsSettings>{LONG}</windowsSettings>"), 1),
            (
                format!("<windowsSettings>\n  {LONG}\n  </windowsSettings>"),
                1,
            ),
            (
                format!("<windowsSettings xmlns='{SETTINGS_2005}'>{LONG}</windowsSettings>"),
                1,
            ),
            ("<windowsSettings/>".into(), 0),
            ("<windowsSettings />".into(), 0),
            (String::new(), 0),
        ] {
            let own = app(&format!(
                "<application xmlns='{V3}'>{settings}</application><!-- x -->"
            ));
            // Without settings the block may be an empty element.
            let empty = own.replace(
                &format!("<application xmlns='{V3}'></application>"),
                &format!("<application xmlns='{V3}'/>"),
            );
            for own in [own, empty] {
                let made = with(&own).unwrap();
                let parsed = document(&made).unwrap();
                let root = parsed.root_element();
                assert!(has_scaling(root), "{made}");
                let blocks = |test: fn(Node<'_, '_>) -> bool| {
                    root.descendants().filter(|n| test(*n)).count()
                };
                assert_eq!(blocks(|n| is(n, V3, "application")), 1, "{made}");
                assert_eq!(blocks(is_settings), 1, "{made}");
                assert_eq!(
                    (count(&made, LONG), parts(&made)),
                    (long, [1, 1, 1, 3]),
                    "{made}"
                );
                assert_eq!(with(&made).unwrap(), made);
            }
        }
    }

    /// `alu winui stage` may meet a program that `build.rs` prepared.
    #[test]
    fn merging_again_changes_nothing() {
        for own in [None, Some(OWN)] {
            let once = merge(own, &some(), Arch::X64).unwrap();
            assert_eq!(with(&once).unwrap(), once);
        }
    }

    /// Windows does not see them, so they do not count: in a comment, of
    /// another namespace, or in another place.
    #[test]
    fn a_setting_windows_does_not_see_does_not_count() {
        for inside in [
            "<!-- <dpiAwareness/> <supportedOS/> -->".to_string(),
            "<x:dpiAwareness xmlns:x='urn:other'>PerMonitor</x:dpiAwareness>".into(),
            format!("<dpiAwareness xmlns='{SETTINGS_2016}'>PerMonitor</dpiAwareness>"),
            format!("<supportedOS xmlns='{COMPATIBILITY}' Id='{WINDOWS_10}'/>")
                .replace("8e0f", "0000"),
            "<assemblyIdentity name='Microsoft.Windows.Common-controls'/>".into(),
        ] {
            let made = with(&app(&inside)).unwrap();
            assert_eq!(parts(&made), [1, 1, 1, 3], "{made}");
        }
    }

    #[test]
    fn an_empty_and_a_prefixed_manifest_are_fine() {
        let made = with(&format!(
            "<assembly xmlns='{V1}' manifestVersion='1.0' />\n"
        ))
        .unwrap();
        assert_eq!(parts(&made), [1, 1, 1, 3]);
        assert!(made.ends_with("</assembly>\n"), "{made}");
        let made = with(&format!("<v1:assembly xmlns:v1='{V1}'></v1:assembly >\n")).unwrap();
        assert!(made.ends_with("</v1:assembly >\n") && parts(&made) == [1, 1, 1, 3]);
        let made = with(&format!(
            "<v1:assembly xmlns:v1='{V1}'/><!-- </assembly> -->"
        ))
        .unwrap();
        assert!(
            made.ends_with("</v1:assembly><!-- </assembly> -->"),
            "{made}"
        );
    }

    #[test]
    fn what_is_no_manifest_is_refused() {
        for other in [
            "",
            "<html></html>",
            "<assembly></assembly>",
            "<assembly xmlns='urn:schemas-microsoft-com:asm.v1'><unclosed></assembly>",
            "<assembly xmlns='urn:schemas-microsoft-com:asm.v1'><x:y/></assembly>",
        ] {
            assert!(with(other).is_err(), "{other}");
        }
    }

    /// Each is said, with both sides where there are two.
    #[test]
    fn what_does_not_go_with_winui_is_an_error() {
        let class = |file: &str, class: &str, model: &str| {
            app(&format!(
                "<file name='{file}' xmlns='{V3}'><activatableClass name='{class}' \
                 threadingModel='{model}' xmlns='{WINRT}'/></file>"
            ))
        };
        let controls = OWN.replace("version=\"6.0.0.0\"", "version=\"5.82.0.0\"");
        let later = OWN.replace("version=\"6.0.0.0\"", "version=\"6.99.0.0\"");
        let token = OWN.replace("6595b64144ccf1df", "0000000000000000");
        for (own, says) in [
            (class("Old.dll", "A.One", "both"), &["Old.dll", "A.dll"][..]),
            (class("A.dll", "A.One", "sta"), &["\"sta\"", "\"both\""]),
            // A part of the DLL's classes: from another version.
            (class("a.DLL", "A.One", "both"), &["A.dll"]),
            (class("B.dll", "B.Two", "both"), &["B.dll"]),
            (controls, &["5.82.0.0", "version 6"]),
            (later, &["6.99.0.0", "6.0.0.0"]),
            (token, &["0000000000000000"]),
            (OWN.replace("8e0f7a12", "4a2f28e3"), &["Windows 10"]),
        ] {
            let error = with(&own).unwrap_err();
            assert!(says.iter().all(|s| error.contains(s)), "{error}");
        }
        // Another class of the app's own is none of these.
        let made = with(&class("Own.dll", "Own.Class", "both")).unwrap();
        assert_eq!(parts(&made), [1, 1, 1, 3]);
    }

    #[test]
    fn other_encodings_are_refused_and_never_no_manifest() {
        let wide: Vec<u8> = OWN.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let marked: Vec<u8> = [0xff, 0xfe].into_iter().chain(wide.clone()).collect();
        for bytes in [&wide[..], &marked, b"<a>\xe4</a>"] {
            assert!(text(bytes).unwrap_err().contains("UTF-8"));
        }
        for name in ["UTF-16", "windows-1252"] {
            let said = format!("<?xml version='1.0' encoding = '{name}' ?><assembly/>");
            assert!(text(said.as_bytes()).unwrap_err().contains(name));
        }
        assert_eq!(text(OWN.as_bytes()).unwrap(), OWN);
        assert_eq!(text("\u{feff}<a/>".as_bytes()).unwrap(), "<a/>");
    }
}
