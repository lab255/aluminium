//! `tests/visual/bless-headless.sh` against reports as the harness writes
//! them (`visual::manifest`): what it must refuse, with every baseline left
//! as it was, and what it must take.
#![cfg(unix)]

use aluminium_testkit::visual::{self, Capture, Outcome, SceneResult};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

const SCENES: [&str; 3] = ["a.dark", "a.light", "b.light"];
const PLATFORMS: [(&str, &str); 3] = [
    ("macos-26", "macos"),
    ("ubuntu-26.04", "linux"),
    ("windows-2025", "windows"),
];

/// A repository with the script, two commits and, per platform, the
/// baselines of `a.light` and of a scene that no longer exists; and the
/// three reports of a run at its second commit, in which `a.light` changed
/// and the rest are new.
struct Repo {
    root: PathBuf,
    first: String,
    head: String,
}

impl Repo {
    fn new(test: &str) -> Self {
        let root = std::env::temp_dir().join(format!("alu-bless-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tests/visual")).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/visual/bless-headless.sh"),
            root.join("tests/visual/bless-headless.sh"),
        )
        .unwrap();
        for (_, os) in PLATFORMS {
            let dir = root.join(format!("tests/visual/baselines/headless-{os}"));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("a.light.layout.txt"), "old\n").unwrap();
            std::fs::write(dir.join("gone.light.layout.txt"), "old\n").unwrap();
        }
        let mut repo = Repo {
            root,
            first: String::new(),
            head: String::new(),
        };
        repo.git(&["init", "--quiet"]);
        repo.first = repo.commit();
        repo.head = repo.commit();
        repo.report(&repo.head, &SCENES);
        repo
    }

    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.root)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    }

    fn commit(&self) -> String {
        self.git(&["commit", "--quiet", "--allow-empty", "-m", "c"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn reports(&self) -> PathBuf {
        self.root.join("reports")
    }

    fn report_dir(&self, image: &str) -> PathBuf {
        self.reports().join(format!("visual-headless-{image}"))
    }

    /// Write the three reports of a run at `revision` that captured
    /// `captured` of the registry's scenes.
    fn report(&self, revision: &str, captured: &[&str]) {
        let names = SCENES.map(String::from);
        for (image, os) in PLATFORMS {
            let dir = self.report_dir(image);
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let results: Vec<SceneResult> = captured
                .iter()
                .map(|name| SceneResult {
                    capture: Capture {
                        name: name.to_string(),
                        layout: format!("{name} on {os}\n"),
                        image: None,
                        no_image: None,
                    },
                    baseline: None,
                    outcome: match *name {
                        "a.light" => Outcome::LayoutChanged("- old".into()),
                        _ => Outcome::New,
                    },
                })
                .collect();
            for result in &results {
                let file = dir.join(format!("{}.layout.txt", result.capture.name));
                std::fs::write(file, &result.capture.layout).unwrap();
            }
            let manifest = visual::manifest(revision, &names, &results);
            std::fs::write(dir.join(visual::MANIFEST), manifest).unwrap();
        }
    }

    /// Every baseline file and its text.
    fn baselines(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for (_, os) in PLATFORMS {
            let dir = self
                .root
                .join(format!("tests/visual/baselines/headless-{os}"));
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                out.insert(
                    format!("{os}/{name}"),
                    std::fs::read_to_string(path).unwrap(),
                );
            }
        }
        out
    }

    fn script(&self, args: &[&str]) -> Command {
        let mut command = Command::new("bash");
        command
            .arg(self.root.join("tests/visual/bless-headless.sh"))
            .args(args)
            .current_dir(&self.root);
        command
    }

    fn bless(&self, options: &[&str]) -> Result<String, String> {
        let reports = self.reports();
        let mut args = vec!["--from", reports.to_str().unwrap()];
        args.extend(options);
        outcome(self.script(&args))
    }

    /// The script must fail saying `why` and leave every baseline alone.
    fn refuses(&self, options: &[&str], why: &str) {
        let before = self.baselines();
        let error = self.bless(options).expect_err(why);
        assert!(error.contains(why), "expected {why:?} in: {error}");
        assert_eq!(self.baselines(), before, "{why}: baselines changed");
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn outcome(mut command: Command) -> Result<String, String> {
    let out = command.output().unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(text)
    } else {
        Err(text)
    }
}

fn whole_run() -> BTreeMap<String, String> {
    let mut want = BTreeMap::new();
    for (_, os) in PLATFORMS {
        for scene in SCENES {
            want.insert(
                format!("{os}/{scene}.layout.txt"),
                format!("{scene} on {os}\n"),
            );
        }
    }
    want
}

/// A run that failed only because its baselines differ is taken whole; the
/// files of no scene go, an image included.
#[test]
fn a_run_whose_baselines_differ_is_taken() {
    let repo = Repo::new("whole");
    let stray = "tests/visual/baselines/headless-linux/a.light.png";
    std::fs::write(repo.root.join(stray), "png").unwrap();
    repo.bless(&[]).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(repo.baselines(), whole_run());
}

/// Astra's reproduction: three directories with one layout each used to
/// leave one baseline per platform.
#[test]
fn a_report_without_every_scene_is_refused() {
    let repo = Repo::new("partial");
    for (image, _) in PLATFORMS {
        std::fs::remove_file(repo.report_dir(image).join(visual::MANIFEST)).unwrap();
        for scene in ["a.dark", "b.light"] {
            let file = repo.report_dir(image).join(format!("{scene}.layout.txt"));
            std::fs::remove_file(file).unwrap();
        }
    }
    repo.refuses(&[], "has no manifest.txt");
    // A run filtered to one scene says so in its manifest.
    repo.report(&repo.head, &["a.light"]);
    repo.refuses(&[], "a.dark was not captured on macos");
}

#[test]
fn a_scene_missing_on_one_platform_is_refused() {
    let repo = Repo::new("one");
    let windows = repo.report_dir("windows-2025");
    // Listed as captured, but the file is empty, then gone.
    let layout = windows.join("b.light.layout.txt");
    std::fs::write(&layout, "").unwrap();
    repo.refuses(&[], "b.light was not captured on windows");
    std::fs::remove_file(&layout).unwrap();
    repo.refuses(&[], "b.light was not captured on windows");

    // The platform's registry lacks the scene: its count is consistent.
    repo.report(&repo.head, &SCENES);
    std::fs::remove_file(&layout).unwrap();
    let manifest = windows.join(visual::MANIFEST);
    let text = std::fs::read_to_string(&manifest).unwrap();
    let shorter = text
        .replace("scenes 3", "scenes 2")
        .replace("captured b.light\n", "");
    std::fs::write(&manifest, shorter).unwrap();
    repo.refuses(&[], "macos and windows captured different scenes");

    // The manifest was cut short.
    std::fs::write(&manifest, text.replace("captured b.light\n", "")).unwrap();
    repo.refuses(&[], "lists 2 scenes of 3");

    // A layout nobody listed.
    repo.report(&repo.head, &SCENES);
    std::fs::write(windows.join("c.light.layout.txt"), "x\n").unwrap();
    repo.refuses(&[], "is no scene of");
}

#[test]
fn another_commits_run_is_refused_unless_named() {
    let repo = Repo::new("revision");
    repo.report(&repo.first, &SCENES);
    repo.refuses(&[], &format!("was captured from {}", repo.first));
    repo.refuses(&["--revision", "no-such-commit"], "is no commit");
    repo.bless(&["--revision", &repo.first[..12]])
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(repo.baselines(), whole_run());
    // A run that did not record its commit is no commit's.
    repo.report("unknown", &SCENES);
    repo.refuses(&[], "was captured from unknown");
}

/// `--only` takes the scenes it names and deletes nothing.
#[test]
fn a_subset_is_taken_only_by_name_and_deletes_nothing() {
    let repo = Repo::new("subset");
    // A scene that was not asked for need not have been captured.
    repo.report(&repo.head, &["a.light", "a.dark"]);
    let mut want = repo.baselines();
    repo.refuses(&["--only", "b"], "b.light was not captured");
    repo.refuses(&["--only", "a.light", "--only", "c"], "c is no scene of");
    repo.bless(&["--only", "a.light"])
        .unwrap_or_else(|e| panic!("{e}"));
    for (_, os) in PLATFORMS {
        want.insert(
            format!("{os}/a.light.layout.txt"),
            format!("a.light on {os}\n"),
        );
    }
    assert_eq!(repo.baselines(), want);
    // Without its appearance: both.
    repo.bless(&["--only", "a"])
        .unwrap_or_else(|e| panic!("{e}"));
    for (_, os) in PLATFORMS {
        want.insert(
            format!("{os}/a.dark.layout.txt"),
            format!("a.dark on {os}\n"),
        );
    }
    assert_eq!(repo.baselines(), want);
}

/// The download path makes the same checks: `gh` here copies the reports.
#[test]
fn a_downloaded_run_is_checked_too() {
    use std::os::unix::fs::PermissionsExt as _;
    let repo = Repo::new("download");
    let bin = repo.root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let gh = bin.join("gh");
    // gh run download <id> --name <name> --dir <dir>
    let copy = format!(
        "#!/bin/sh\nmkdir -p \"$7\" && cp \"{}/$5/\"* \"$7\"\n",
        repo.reports().display()
    );
    std::fs::write(&gh, copy).unwrap();
    std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let download = || {
        let mut command = repo.script(&["123"]);
        command.env("PATH", &path);
        outcome(command)
    };
    repo.report(&repo.first, &SCENES);
    let before = repo.baselines();
    let error = download().expect_err("another commit");
    assert!(error.contains("was captured from"), "{error}");
    assert_eq!(repo.baselines(), before);
    repo.report(&repo.head, &SCENES);
    download().unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(repo.baselines(), whole_run());
}
