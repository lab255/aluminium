//! Our stage against what Microsoft's own build makes of a program of ours
//! (`tests/reference/`), for the same packages and processor.
//!
//! The comparison needs that build, so the test is ignored by default;
//! `.github/scripts/winui-reference.sh` builds the reference and runs it.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use roxmltree::{Document, Node};

use crate::fetch::{sha256_of, Source};
use crate::pe::Pe;
use crate::pin::{Pin, RESOURCES};
use crate::{Arch, Setup};

/// Something one side has and the other has not: which side, what kind of
/// thing, its name.
type Difference = (&'static str, &'static str, String);

fn differences(
    kind: &'static str,
    ours: &BTreeSet<String>,
    theirs: &BTreeSet<String>,
) -> Vec<Difference> {
    let only = |side, a: &BTreeSet<String>, b: &BTreeSet<String>| {
        let names: Vec<_> = a.difference(b).map(|n| (side, kind, n.clone())).collect();
        names
    };
    let mut found = only("ours", ours, theirs);
    found.extend(only("theirs", theirs, ours));
    found
}

/// The files under `folder`, `path sha`: the same name with other bytes is
/// a difference on both sides. Windows' names have no case.
fn files(folder: &Path) -> BTreeSet<String> {
    fn walk(folder: &Path, root: &Path, found: &mut BTreeSet<String>) {
        for entry in fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, root, found);
                continue;
            }
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            let name = name.replace('\\', "/").to_lowercase();
            let hash = sha256_of(&fs::read(&path).unwrap());
            found.insert(format!("{name} {hash}"));
        }
    }
    let mut found = BTreeSet::new();
    walk(folder, folder, &mut found);
    found
}

fn elements<'a>(node: Node<'a, 'a>) -> impl Iterator<Item = Node<'a, 'a>> {
    node.children().filter(Node::is_element)
}

/// Put `line` in, marked when it is there: twice is not once.
fn say(said: &mut BTreeSet<String>, mut line: String) {
    while !said.insert(line.clone()) {
        line.push_str(" (again)");
    }
}

/// What a manifest says, whatever its prefixes, order and spelling: a line
/// for each element that says something, with those around it, all by their
/// namespaces, and its attributes and text as they are. A DLL's name has no
/// case.
fn meaning(manifest: &str) -> BTreeSet<String> {
    fn walk(node: Node<'_, '_>, around: &str, said: &mut BTreeSet<String>) {
        let in_full = |namespace: Option<&str>, name: &str| match namespace {
            Some(namespace) => format!("{{{namespace}}}{name}"),
            None => name.to_string(),
        };
        let tag = node.tag_name();
        let mut here = format!("{around}/{}", in_full(tag.namespace(), tag.name()));
        let mut attributes: Vec<_> = node
            .attributes()
            .map(|a| (in_full(a.namespace(), a.name()), a.value().to_string()))
            .collect();
        attributes.sort();
        if tag.name() == "file" {
            for (_, value) in attributes.iter_mut().filter(|(name, _)| name == "name") {
                value.make_ascii_lowercase();
            }
        }
        for (name, value) in attributes {
            here.push_str(&format!(" {name}={value:?}"));
        }
        // Between elements there are line ends; anything else is said.
        let text: String = node
            .children()
            .filter_map(|n| n.text().filter(|_| n.is_text()))
            .collect();
        let leaf = elements(node).next().is_none();
        if leaf || !text.trim().is_empty() {
            say(said, format!("{here} = {text:?}"));
        }
        for child in elements(node) {
            walk(child, &here, said);
        }
    }
    let mut said = BTreeSet::new();
    let manifest = Document::parse(manifest).expect("a manifest that is XML");
    walk(manifest.root_element(), "", &mut said);
    said
}

/// The lines about WinUI's DLLs and the others.
fn of_dlls(manifest: BTreeSet<String>) -> (BTreeSet<String>, BTreeSet<String>) {
    let files = |line: &String| line.contains("}file name=");
    manifest.into_iter().partition(files)
}

/// The resources in a dump of `makepri`, a line for each candidate: its
/// place without the program's name, what it is for, its kind and the hash
/// of its value.
fn resource_lines(dump: &str) -> BTreeSet<String> {
    fn walk(node: Node<'_, '_>, line: &mut String) {
        line.push_str(&format!(" <{}", node.tag_name().name()));
        let language = node.attribute("name") == Some("Language");
        // `index` counts the qualifiers in the order they came.
        for attribute in node.attributes().filter(|a| a.name() != "index") {
            let value = match attribute.name() {
                // The names of languages have no case.
                "value" if language => attribute.value().to_lowercase(),
                _ => attribute.value().to_string(),
            };
            line.push_str(&format!(" {}={value:?}", attribute.name()));
        }
        if elements(node).next().is_none() {
            let text = node.text().unwrap_or_default();
            line.push_str(&format!(" {}", sha256_of(text.as_bytes())));
        }
        for child in elements(node) {
            walk(child, line);
        }
        line.push('>');
    }
    let mut said = BTreeSet::new();
    let dump = Document::parse(dump.trim_start_matches('\u{feff}')).expect("makepri's XML");
    let resources = dump
        .descendants()
        .filter(|n| n.has_tag_name("NamedResource"));
    for resource in resources {
        let uri = resource.attribute("uri").expect("a resource's uri");
        let inside = uri.strip_prefix("ms-resource://");
        let inside = inside.and_then(|u| u.split_once('/'));
        let place = inside.expect("a uri with a program's name").1;
        let mut any = false;
        for candidate in elements(resource) {
            let mut line = place.to_string();
            walk(candidate, &mut line);
            say(&mut said, line);
            any = true;
        }
        assert!(any, "a resource without a value: {uri}");
    }
    said
}

/// A line of `differences.txt`: `side kind name: reason`, the name in full.
struct Allowed<'a> {
    side: &'a str,
    kind: &'a str,
    name: &'a str,
    reason: &'a str,
}

fn allowed(list: &str) -> Vec<Allowed<'_>> {
    let lines = list
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'));
    lines
        .map(|line| {
            let (what, reason) = line.split_once(": ").expect("a reason after \": \"");
            let words: Vec<&str> = what.splitn(3, ' ').collect();
            let [side, kind, name] = words[..] else {
                panic!("side, kind, name: {line}");
            };
            assert!(["ours", "theirs"].contains(&side), "{line}");
            assert!(["file", "manifest", "resource"].contains(&kind), "{line}");
            assert!(!reason.trim().is_empty(), "{line}");
            Allowed {
                side,
                kind,
                name,
                reason,
            }
        })
        .collect()
}

impl Allowed<'_> {
    fn covers(&self, (side, kind, name): &Difference) -> bool {
        // A file's name is followed by its hash, which changes.
        let name = match *kind {
            "file" => name.rsplit_once(' ').expect("a hash").0,
            _ => name,
        };
        self.side == *side && self.kind == *kind && self.name == name
    }
}

/// Every difference with its reason, or what is wrong: a difference nobody
/// explained, or an explanation of nothing.
fn explain(found: &[Difference], list: &str) -> Result<Vec<String>, Vec<String>> {
    let allowed = allowed(list);
    let mut used = vec![false; allowed.len()];
    let (mut lines, mut wrong) = (Vec::new(), Vec::new());
    for difference in found {
        let (side, kind, name) = difference;
        match allowed.iter().position(|a| a.covers(difference)) {
            Some(at) => {
                used[at] = true;
                lines.push(format!(
                    "only {side}: {kind} {name}: {}",
                    allowed[at].reason
                ));
            }
            None => wrong.push(format!("not explained: only {side}: {kind} {name}")),
        }
    }
    for (allowed, used) in allowed.iter().zip(used) {
        if !used {
            let Allowed {
                side, kind, name, ..
            } = allowed;
            wrong.push(format!("explains nothing: {side} {kind} {name}"));
        }
    }
    if wrong.is_empty() {
        Ok(lines)
    } else {
        Err(wrong)
    }
}

fn manifest_of(program: &Path) -> String {
    let bytes = fs::read(program).unwrap();
    let pe = Pe::read(&bytes).expect("a program");
    let manifest = pe.manifest().expect("a manifest that can be read");
    manifest.expect("a program with a manifest").text
}

/// The newest `makepri.exe` of the Windows SDKs in their usual place, which
/// reads `.pri` files.
fn makepri() -> PathBuf {
    let kits = std::env::var_os("ProgramFiles(x86)").expect("a Windows computer");
    let tools = Path::new(&kits).join("Windows Kits/10/bin");
    let versions = fs::read_dir(&tools).expect("a Windows SDK").flatten();
    let found = versions.filter_map(|entry| {
        let name = entry.file_name().into_string().ok()?;
        let version: Vec<u32> = name.split('.').map_while(|n| n.parse().ok()).collect();
        let tool = entry.path().join("x64/makepri.exe");
        tool.is_file().then_some((version, tool))
    });
    found.max().expect("makepri.exe of a Windows SDK").1
}

/// WINUI_REFERENCE: the folder MSBuild made. WINUI_ARCH: x64 or arm64.
/// WINUI_PROGRAMS: programs whose manifests `build.rs` or `alu winui stage`
/// merged, separated by `;`, each `program=its own manifest`, from the
/// repository's folder. For a program that had one before it was staged, that
/// program is named: its linker may have added to the file it was built from.
#[test]
#[ignore = "needs MSBuild's output: .github/scripts/winui-reference.sh"]
fn the_stage_is_what_msbuild_makes() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let reference = PathBuf::from(var("WINUI_REFERENCE"));
    let arch = Arch::named(&var("WINUI_ARCH")).expect("x64 or arm64");
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/reference/app.manifest");
    let setup = Setup::new().accept_microsoft_licence().manifest(app);
    let folder = crate::scratch::Scratch::new();
    let (staged, merged) = setup.stage_for_build(&folder, arch).unwrap();
    println!(
        "{} files, {} bytes, {}, Windows App SDK {}",
        staged.paths.len(),
        staged.bytes,
        arch.name(),
        crate::version()
    );

    let mut found = differences("file", &files(&folder), &files(&reference));

    let merged = meaning(&merged);
    let theirs = meaning(&manifest_of(&reference.join("Reference.exe")));
    let count = |set: &BTreeSet<String>, what| set.iter().filter(|l| l.contains(what)).count();
    for (side, set) in [("ours", &merged), ("theirs", &theirs)] {
        println!(
            "manifest, {side}: {} classes, {} stubs, {} lines",
            count(set, "}activatableClass "),
            count(set, "}comInterfaceProxyStub "),
            set.len()
        );
    }
    found.extend(differences("manifest", &merged, &theirs));
    // A program of ours has the stage's classes, which are compared with
    // MSBuild's above, and all else is its own.
    let (classes, _) = of_dlls(merged);
    let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for pair in var("WINUI_PROGRAMS").split(';').filter(|p| !p.is_empty()) {
        let (program, own_name) = pair.split_once('=').expect("program=manifest");
        let own = repository.join(own_name);
        let own = meaning(&match own.extension() {
            Some(exe) if exe == "exe" => manifest_of(&own),
            _ => fs::read_to_string(&own).unwrap(),
        });
        let (its_classes, its_own) = of_dlls(meaning(&manifest_of(&repository.join(program))));
        assert_eq!(
            differences("class", &its_classes, &classes),
            [],
            "{program}"
        );
        assert_eq!(differences("setting", &its_own, &own), [], "{program}");
        println!(
            "{program}: the stage's {} classes, and the {} lines of {own_name}",
            its_classes.len(),
            its_own.len()
        );
    }

    let dump = |file: &Path| {
        let to = folder.join("dump.xml");
        let made = std::process::Command::new(makepri())
            .args(["dump", "/dt", "Detailed", "/o", "/if"])
            .arg(file)
            .arg("/of")
            .arg(&to)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
        resource_lines(&fs::read_to_string(to).unwrap())
    };
    let ours = dump(&folder.join(RESOURCES));
    let theirs = dump(&reference.join("Reference.pri"));
    println!("resources: ours {}, theirs {}", ours.len(), theirs.len());
    assert!(ours.len() > 100, "a dump that was read");
    found.extend(differences("resource", &ours, &theirs));

    let list = include_str!("../tests/reference/differences.txt");
    match explain(&found, list) {
        Ok(lines) => println!(
            "{} differences, all explained:\n{}",
            lines.len(),
            lines.join("\n")
        ),
        Err(wrong) => panic!("{} faults:\n{}", wrong.len(), wrong.join("\n")),
    }
}

/// None of Microsoft's DLLs asks for a C++ runtime that is not in Windows.
/// A pin that changes this has to bring those files or say so.
#[test]
#[ignore = "downloads the runtime: .github/scripts/winui-reference.sh"]
fn the_runtime_needs_no_visual_cpp() {
    let source = Source::nuget(Setup::new().cache).unwrap();
    for arch in [Arch::X64, Arch::Arm64] {
        let mut crt = BTreeSet::new();
        let mut dlls = 0;
        let pin = Pin::of(arch);
        for package in &pin.packages {
            let of_it = Setup::new();
            let files = source.package(package, |folder| of_it.of_package(&pin, package, folder));
            for (path, bytes) in files.unwrap().0 {
                if !path.ends_with(".dll") {
                    continue;
                }
                let pe = Pe::read(&bytes).expect("a DLL");
                assert_eq!(pe.arch, Some(arch), "{path}");
                let imports = pe.imports();
                assert_eq!(crate::pe::needs_visual_cpp(&imports), [""; 0], "{path}");
                crt.extend(
                    imports
                        .into_iter()
                        .filter(|i| i.starts_with("api-ms-win-crt-") || i.starts_with("ucrt")),
                );
                dlls += 1;
            }
        }
        println!(
            "{}: {dlls} DLLs, none needs Visual C++'s; of Windows' own C library: {crt:?}",
            arch.name()
        );
    }
}

#[test]
fn a_manifest_means_the_same_in_other_words() {
    let ours = "<assembly xmlns='a'><assemblyIdentity name='me'/>\
        <x:file xmlns:x='f' name='A.dll'><y:c xmlns:y='w' name='C' model='both'/></x:file>\
        <s><d>PerMonitorV2</d></s></assembly>";
    let theirs = "<?xml version='1.0'?><a:assembly xmlns:a='a'>\n <a:s><a:d>PerMonitorV2</a:d>\
        </a:s><f:file xmlns:f='f' name='a.DLL'><c xmlns='w' model='both' name='C'></c></f:file>\n\
        <a:assemblyIdentity name='me'/></a:assembly>";
    assert_eq!(meaning(ours), meaning(theirs));
    let (classes, own) = of_dlls(meaning(ours));
    let lines = |set: BTreeSet<String>| set.into_iter().collect::<Vec<_>>();
    assert_eq!(
        lines(classes),
        ["/{a}assembly/{f}file name=\"a.dll\"/{w}c model=\"both\" name=\"C\" = \"\""]
    );
    assert_eq!(
        lines(own),
        [
            "/{a}assembly/{a}assemblyIdentity name=\"me\" = \"\"",
            "/{a}assembly/{a}s/{a}d = \"PerMonitorV2\""
        ]
    );
    // Each is a difference: another DLL, another setting, space in it,
    // another namespace of an element that looks the same, another place.
    for (from, to) in [
        ("A.dll", "B.dll"),
        ("V2", ""),
        ("V2<", "V2 <"),
        ("xmlns:y='w'", "xmlns:y='v'"),
        ("<s><d>PerMonitorV2</d></s>", "<d>PerMonitorV2</d>"),
    ] {
        let other = ours.replace(from, to);
        assert_ne!(other, ours);
        let found = differences("manifest", &meaning(&other), &meaning(theirs));
        assert_eq!(found.len(), 2, "{found:?}");
    }
    // A setting that is there twice.
    let twice = ours.replace("<d>", "<d>PerMonitorV2</d><d>");
    assert_eq!(
        differences("manifest", &meaning(&twice), &meaning(ours)).len(),
        1
    );
}

#[test]
fn resources_are_compared_by_place_and_content() {
    let dump = |name: &str, value: &str| {
        format!(
            "<PriInfo><ResourceMap name='{name}'><NamedResource name='a' uri='ms-resource://{name}/Files/a'>\
             <Candidate type='String'><QualifierSet><Qualifier name='Language' value='de-DE' \
             index='{}'/><Qualifier name='Theme' value='Dark'/></QualifierSet><Value>{value}</Value>\
             </Candidate></NamedResource></ResourceMap></PriInfo>",
            name.len()
        )
    };
    let one = dump("One", "Text");
    let lines = resource_lines(&one);
    assert_eq!(lines.len(), 1);
    let same = dump("Another", "Text").replace("de-DE", "DE-DE");
    assert_eq!(lines, resource_lines(&same));
    for other in [
        one.replace("de-DE", "de-AT"),
        one.replace("Dark", "dark"),
        one.replace("Files/a", "Files/b"),
        dump("One", "text"),
        dump("One", " Text"),
        dump("One", "Text\n"),
    ] {
        assert_ne!(lines, resource_lines(&other), "{other}");
    }
}

#[test]
fn every_difference_needs_a_reason_and_every_reason_a_difference() {
    let found = [
        ("theirs", "file", "a/b.winmd 00".to_string()),
        ("theirs", "manifest", "stub".to_string()),
    ];
    let list = "# note\ntheirs file a/b.winmd: for compilers\ntheirs manifest stub: not used\n";
    assert_eq!(explain(&found, list).unwrap().len(), 2);
    let faults = |list: &str| explain(&found, list).unwrap_err().len();
    // One without a reason, one that explains nothing, one for another side,
    // one that would cover more than it names.
    assert_eq!(faults("theirs file a/b.winmd: for compilers"), 1);
    assert_eq!(explain(&found[..1], list).unwrap_err().len(), 1);
    assert_eq!(faults(&list.replace("theirs file", "ours file")), 2);
    assert_eq!(faults(&list.replace("a/b.winmd", "*.winmd")), 2);
}

/// The list that is checked in can be read, and names each thing once.
#[test]
fn the_list_of_differences_has_its_form() {
    let list = allowed(include_str!("../tests/reference/differences.txt"));
    let names: BTreeSet<_> = list.iter().map(|a| (a.side, a.kind, a.name)).collect();
    assert!(!list.is_empty() && names.len() == list.len());
    assert!(list.iter().all(|a| !a.name.contains('*')));
}
