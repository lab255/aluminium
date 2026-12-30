//! Our stage against what Microsoft's own build makes of a program of ours
//! (`tests/reference/`), for the same packages and processor.
//!
//! The comparison needs that build, so the test is ignored by default;
//! `.github/scripts/winui-reference.sh` builds the reference and runs it.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use crate::pe::Pe;
use crate::pin::RESOURCES;
use crate::xml::{parts, unescape, Part};
use crate::{resources, Arch, Setup};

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
            use sha2::{Digest as _, Sha256};
            let name = path.strip_prefix(root).unwrap().to_str().unwrap();
            let name = name.replace('\\', "/").to_lowercase();
            let hash = Sha256::digest(fs::read(&path).unwrap());
            let hash: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
            found.insert(format!("{name} {hash}"));
        }
    }
    let mut found = BTreeSet::new();
    walk(folder, folder, &mut found);
    found
}

/// What a manifest says, whatever its prefixes, order and spelling: a line
/// for each class and stub with its DLL, and for each setting. The name the
/// program gives itself is left out.
fn meaning(manifest: &str) -> BTreeSet<String> {
    let mut said = BTreeSet::new();
    let mut path: Vec<String> = Vec::new();
    let mut file = String::new();
    for part in parts(manifest.trim_start_matches('\u{feff}')) {
        match part {
            Part::Close => {
                path.pop();
            }
            Part::Text(text) => {
                let name = path.last().expect("text is inside something");
                said.insert(format!("{name} = {}", unescape(text)));
            }
            Part::Open(tag) => {
                let own_name = tag.name == "assemblyIdentity" && path.len() == 1;
                path.push(tag.name.to_string());
                if tag.name == "file" {
                    file = tag.attribute("name").unwrap().to_lowercase();
                    continue;
                }
                let mut attributes: Vec<_> = tag
                    .attributes()
                    .filter(|(name, _)| !name.starts_with("xmlns") && *name != "manifestVersion")
                    .map(|(name, value)| format!("{name}={}", unescape(value)))
                    .collect();
                attributes.sort();
                if own_name || attributes.is_empty() {
                    continue;
                }
                let line = format!("{} {}", tag.name, attributes.join(" "));
                let in_file = path.iter().any(|p| p == "file");
                said.insert(if in_file {
                    format!("{file}: {line}")
                } else {
                    line
                });
            }
        }
    }
    said
}

/// The resources in a dump of `makepri`, a line for each candidate: its
/// place without the program's name, what it is for, its kind and bytes.
fn resource_lines(dump: &str) -> BTreeSet<String> {
    let mut said = BTreeSet::new();
    let (mut place, mut candidate) = (String::new(), String::new());
    let mut open = Vec::new();
    for part in parts(dump.trim_start_matches('\u{feff}')) {
        match part {
            Part::Open(tag) => {
                match tag.name {
                    "NamedResource" => {
                        let uri = tag.attribute("uri").expect("a resource's uri");
                        let inside = uri
                            .strip_prefix("ms-resource://")
                            .and_then(|u| u.split_once('/'));
                        place = inside.expect("a uri with a program's name").1.to_string();
                    }
                    "Candidate" | "Qualifier" => {
                        if tag.name == "Candidate" {
                            candidate.clear();
                        }
                        // `index` counts qualifiers in the order they came;
                        // the names of languages have no case.
                        for (name, value) in tag.attributes().filter(|(n, _)| *n != "index") {
                            candidate.push_str(&format!(" {name}={}", value.to_lowercase()));
                        }
                    }
                    _ => {}
                }
                open.push(tag.name.to_string());
            }
            Part::Text(text) => {
                if open.iter().any(|t| t == "Candidate") {
                    use sha2::{Digest as _, Sha256};
                    let hash = Sha256::digest(text.as_bytes());
                    candidate.push_str(&format!(
                        " {:02x}{:02x}{:02x}{:02x}",
                        hash[0], hash[1], hash[2], hash[3]
                    ));
                }
            }
            Part::Close => {
                if open.pop().as_deref() == Some("Candidate") {
                    said.insert(format!("{place}{candidate}"));
                }
            }
        }
    }
    said
}

/// A line of `differences.txt`: `side kind name: reason`. A `*` in the name
/// stands for anything.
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
        self.side == *side && self.kind == *kind && like(self.name, name)
    }
}

fn like(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == name,
        Some((start, rest)) => name.strip_prefix(start).is_some_and(|name| {
            let ends = name.char_indices().map(|(at, _)| at).chain([name.len()]);
            ends.into_iter().any(|at| like(rest, &name[at..]))
        }),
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
    pe.manifest().expect("a program with a manifest").text
}

/// WINUI_REFERENCE: the folder MSBuild made. WINUI_ARCH: x64 or arm64.
/// WINUI_PROGRAMS: programs whose manifests `build.rs` or `alu winui stage`
/// merged, separated by `;`, each from an app manifest that says the same as
/// the reference's.
#[test]
#[ignore = "needs MSBuild's output: .github/scripts/winui-reference.sh"]
fn the_stage_is_what_msbuild_makes() {
    let var = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is not set"));
    let reference = PathBuf::from(var("WINUI_REFERENCE"));
    let arch = Arch::named(&var("WINUI_ARCH")).expect("x64 or arm64");
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/reference/app.manifest");
    let setup = Setup::new().accept_microsoft_licence().manifest(app);
    let folder = crate::scratch::Scratch::new();
    let staged = setup.stage(&folder, arch).unwrap();
    println!(
        "{} files, {} bytes, {}, Windows App SDK {}",
        staged.files,
        staged.bytes,
        arch.name(),
        crate::version()
    );

    let mut found = differences("file", &files(&folder), &files(&reference));

    let merged = meaning(&setup.merged_manifest(&staged).unwrap());
    let theirs = meaning(&manifest_of(&reference.join("Reference.exe")));
    let count = |set: &BTreeSet<String>, what| set.iter().filter(|l| l.contains(what)).count();
    for (side, set) in [("ours", &merged), ("theirs", &theirs)] {
        println!(
            "manifest, {side}: {} classes, {} stubs, {} lines",
            count(set, ": activatableClass "),
            count(set, ": comInterfaceProxyStub "),
            set.len()
        );
    }
    found.extend(differences("manifest", &merged, &theirs));
    for program in var("WINUI_PROGRAMS").split(';').filter(|p| !p.is_empty()) {
        let own = meaning(&manifest_of(Path::new(program)));
        assert_eq!(differences("manifest", &own, &merged), [], "{program}");
        println!("{program}: the same manifest");
    }

    let dump = |file: &Path| {
        let to = folder.join("dump.xml");
        let made = std::process::Command::new(resources::makepri().unwrap())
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
    let setup = Setup::new().accept_microsoft_licence();
    for arch in [Arch::X64, Arch::Arm64] {
        let mut crt = BTreeSet::new();
        let mut dlls = 0;
        for package in crate::packages() {
            let folder = setup.package(package.name).unwrap();
            for file in crate::pin::files(arch).filter(|f| f.package == package.name) {
                let path = folder
                    .join(crate::stage::runtime_folder(&package, arch))
                    .join(file.path);
                if !file.path.ends_with(".dll") {
                    continue;
                }
                let bytes = fs::read(&path).unwrap();
                let pe = Pe::read(&bytes).expect("a DLL");
                assert_eq!(pe.arch, Some(arch), "{}", file.path);
                let imports = pe.imports();
                assert_eq!(
                    crate::pe::needs_visual_cpp(&imports),
                    [""; 0],
                    "{}",
                    file.path
                );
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
        <x:file name='A.dll'><y:activatableClass name='C' threadingModel='both'/></x:file>\
        <s><dpiAwareness>PerMonitorV2</dpiAwareness></s></assembly>";
    let theirs = "<?xml version='1.0'?><a:assembly xmlns:a='a'><a:s><b:dpiAwareness>PerMonitorV2\
        </b:dpiAwareness></a:s><f:file name='a.DLL'><w:activatableClass threadingModel='both' \
        name='C'></w:activatableClass></f:file></a:assembly>";
    assert_eq!(meaning(ours), meaning(theirs));
    assert_eq!(
        meaning(ours).into_iter().collect::<Vec<_>>(),
        [
            "a.dll: activatableClass name=C threadingModel=both",
            "dpiAwareness = PerMonitorV2"
        ]
    );
    // Another DLL for the class, another setting: each is a difference.
    for other in [ours.replace("A.dll", "B.dll"), ours.replace("V2", "")] {
        assert_eq!(
            differences("manifest", &meaning(&other), &meaning(theirs)).len(),
            2
        );
    }
}

#[test]
fn resources_are_compared_by_place_and_content() {
    let dump = |name: &str, value: &str| {
        format!(
            "<PriInfo><ResourceMap name='{name}'><NamedResource name='a' uri='ms-resource://{name}/Files/a'>\
             <Candidate type='EmbeddedData'><QualifierSet><Qualifier name='Language' value='de-DE' \
             index='{}'/></QualifierSet><Base64Value>{value}</Base64Value></Candidate></NamedResource></ResourceMap></PriInfo>",
            name.len()
        )
    };
    let lines = resource_lines(&dump("One", "AAAA"));
    assert_eq!(lines.len(), 1);
    assert_eq!(
        lines,
        resource_lines(&dump("Another", "AAAA").replace("de-DE", "DE-DE"))
    );
    assert_ne!(
        lines,
        resource_lines(&dump("One", "AAAA").replace("de-DE", "de-AT"))
    );
    assert_ne!(lines, resource_lines(&dump("One", "AAAB")));
}

#[test]
fn every_difference_needs_a_reason_and_every_reason_a_difference() {
    let found = [
        ("theirs", "file", "a/b.winmd 00".to_string()),
        ("theirs", "manifest", "stub".to_string()),
    ];
    let list = "# note\ntheirs file *.winmd: for compilers\ntheirs manifest stub: not used\n";
    assert_eq!(explain(&found, list).unwrap().len(), 2);
    // One without a reason, one that explains nothing, one for another side.
    assert_eq!(
        explain(&found, "theirs file *.winmd: for compilers")
            .unwrap_err()
            .len(),
        1
    );
    assert_eq!(explain(&found[..1], list).unwrap_err().len(), 1);
    assert_eq!(
        explain(&found, &list.replace("theirs file", "ours file"))
            .unwrap_err()
            .len(),
        2
    );
}

/// The list that is checked in can be read.
#[test]
fn the_list_of_differences_has_its_form() {
    assert!(!allowed(include_str!("../tests/reference/differences.txt")).is_empty());
}
