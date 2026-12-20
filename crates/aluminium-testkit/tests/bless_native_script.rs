//! `tests/visual/bless-native.sh` against native reports as the harness
//! writes them (`visual::report::write`, `visual::manifest`): what it must
//! refuse, with every golden left as it was, and what it must take.
#![cfg(unix)]

use aluminium_testkit::visual::{self, Capture, Image, Outcome, SceneResult, Tolerance};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

const SCENES: [&str; 3] = ["a.dark", "a.light", "b.light"];
const IMAGES: [&str; 3] = ["macos-26", "ubuntu-26.04", "windows-2025"];

/// A repository with the script, two commits and, per image, the goldens
/// of `a.light` and of a scene that no longer exists; and the reports of a
/// run at its second commit, in which `b.light` was not captured on Linux.
struct Repo {
    root: PathBuf,
    first: String,
    head: String,
}

/// A 4x4 picture of one shade with a darker corner: not blank.
fn picture(shade: u8) -> Image {
    let mut image = Image::filled(4, 4, [shade, shade, shade, 255]);
    image.fill_rect(0, 0, 2, 2, [0, 0, 0, 255]);
    image
}

impl Repo {
    fn new(test: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("alu-bless-native-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("tests/visual")).unwrap();
        std::fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/visual/bless-native.sh"),
            root.join("tests/visual/bless-native.sh"),
        )
        .unwrap();
        for image in IMAGES {
            let dir = root.join(format!("tests/visual/baselines/{image}"));
            std::fs::create_dir_all(&dir).unwrap();
            for file in [
                "a.light.layout.txt",
                "a.light.png",
                "gone.light.layout.txt",
                "gone.light.png",
            ] {
                std::fs::write(dir.join(file), "old\n").unwrap();
            }
        }
        let mut repo = Repo {
            root,
            first: String::new(),
            head: String::new(),
        };
        repo.git(&["init", "--quiet"]);
        repo.first = repo.commit();
        repo.head = repo.commit();
        repo.report(&repo.head);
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

    /// The reports of a run at `revision`, laid out as `gh run download`
    /// leaves the `visual-<image>` artifacts.
    fn report(&self, revision: &str) {
        let names = SCENES.map(String::from);
        for (index, image) in IMAGES.into_iter().enumerate() {
            let dir = self.reports().join(format!("visual-{image}/visual-report"));
            let _ = std::fs::remove_dir_all(&dir);
            let results: Vec<SceneResult> = SCENES
                .iter()
                .map(|name| {
                    if image == "ubuntu-26.04" && *name == "b.light" {
                        return SceneResult::not_captured(name, "expected failure".into());
                    }
                    SceneResult {
                        capture: Capture {
                            name: name.to_string(),
                            layout: format!("{name} on {image}\n"),
                            image: Some(picture(100 + index as u8)),
                            no_image: None,
                        },
                        baseline: None,
                        outcome: Outcome::New,
                    }
                })
                .collect();
            visual::report::write(&dir, "test", &Tolerance::default(), &results).unwrap();
            let manifest = visual::manifest(revision, &names, &results);
            std::fs::write(dir.join(visual::MANIFEST), manifest).unwrap();
        }
    }

    /// Every golden file and its bytes.
    fn goldens(&self) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        for image in IMAGES {
            let dir = self.root.join(format!("tests/visual/baselines/{image}"));
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().to_string_lossy().into_owned();
                out.insert(format!("{image}/{name}"), std::fs::read(path).unwrap());
            }
        }
        out
    }

    fn bless(&self, options: &[&str]) -> Result<String, String> {
        let reports = self.reports();
        let out = Command::new("bash")
            .arg(self.root.join("tests/visual/bless-native.sh"))
            .args(["--from", reports.to_str().unwrap()])
            .args(options)
            .current_dir(&self.root)
            .output()
            .unwrap();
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

    /// The script must fail saying `why` and leave every golden alone.
    fn refuses(&self, options: &[&str], why: &str) {
        let before = self.goldens();
        let error = self.bless(options).expect_err(why);
        assert!(error.contains(why), "expected {why:?} in: {error}");
        assert_eq!(self.goldens(), before, "{why}: goldens changed");
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// The run is taken whole: each image's goldens are its captures, pixels
/// and layout, and the goldens of scenes it did not capture are deleted.
#[test]
fn a_run_is_taken_whole() {
    let repo = Repo::new("whole");
    let out = repo.bless(&[]).unwrap_or_else(|e| panic!("{e}"));
    assert!(
        out.contains(
            "ubuntu-26.04: not captured (expected failures or broken), no golden: b.light"
        ),
        "{out}"
    );
    let goldens = repo.goldens();
    let mut want: Vec<String> = Vec::new();
    for image in IMAGES {
        for scene in SCENES {
            if image == "ubuntu-26.04" && scene == "b.light" {
                continue;
            }
            want.push(format!("{image}/{scene}.layout.txt"));
            want.push(format!("{image}/{scene}.png"));
        }
    }
    want.sort();
    assert_eq!(goldens.keys().cloned().collect::<Vec<_>>(), want);
    assert_eq!(
        goldens["macos-26/a.dark.layout.txt"],
        b"a.dark on macos-26\n".to_vec()
    );
    let taken = Image::from_png(&goldens["windows-2025/b.light.png"]).unwrap();
    assert_eq!(taken.pixel(3, 3), picture(102).pixel(3, 3));
}

/// `--only` takes the scenes it names, both appearances for a bare name,
/// and deletes nothing; `--image` limits it to one image.
#[test]
fn only_takes_the_scenes_named() {
    let repo = Repo::new("only");
    let before = repo.goldens();
    repo.bless(&["--only", "a", "--image", "macos-26"])
        .unwrap_or_else(|e| panic!("{e}"));
    let after = repo.goldens();
    for image in ["ubuntu-26.04", "windows-2025"] {
        for (file, bytes) in &before {
            if file.starts_with(image) {
                assert_eq!(after.get(file), Some(bytes), "{file}");
            }
        }
    }
    assert!(after.contains_key("macos-26/gone.light.png"));
    assert!(after.contains_key("macos-26/a.dark.png"));
    assert!(!after.contains_key("macos-26/b.light.png"));
    assert_eq!(
        after["macos-26/a.light.layout.txt"],
        b"a.light on macos-26\n".to_vec()
    );
}

#[test]
fn a_run_of_another_commit_or_a_scene_not_captured_is_refused() {
    let repo = Repo::new("refuse");
    let first = repo.first.clone();
    repo.refuses(
        &["--revision", &first],
        &format!("was captured from {}, not {first}", repo.head),
    );
    repo.refuses(
        &["--only", "b.light"],
        "b.light was not captured on ubuntu-26.04",
    );
    repo.refuses(&["--image", "macos-15"], "not a pinned runner image");
    std::fs::remove_file(
        repo.reports()
            .join("visual-windows-2025/visual-report/a.dark.actual.png"),
    )
    .unwrap();
    repo.refuses(&[], "windows-2025: a.dark has no layout or no pixels");
}
