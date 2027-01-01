//! Visual snapshots: window captures compared with per-runner-image
//! baselines (`DESIGN_SYSTEM.md` §9.2).
//!
//! A scenario takes a capture with [`Step::Capture`](crate::Step::Capture).
//! The target returns the window's layout (its rendered frame dump) and,
//! where the backend can render in process, its pixels ([`Capture`]).
//! [`compare`] then applies the tolerance policy:
//!
//! 1. **Layout first.** The capture's layout must equal the baseline's
//!    exactly, but for the numbers of the widgets' ids ([`layout_diff`]); a
//!    moved frame is a layout failure, reported as such, and the
//!    pixels are not compared.
//! 2. **Pixels**, through [`diff`] under a [`Tolerance`].
//!
//! Baselines live in `tests/visual/baselines/<runner image>/<scene>.png`
//! and `<scene>.layout.txt` ([`baseline_dir`]); they are written only with
//! `ALUMINIUM_BLESS=1`, never automatically. [`report::write`] renders the
//! results as an HTML report with the baseline, the capture and the
//! difference mask side by side.
//!
//! Visual results are report-only in wave 3 (decision D6): the `visual`
//! harness exits 0 whatever the comparison says unless
//! `ALUMINIUM_VISUAL_GATE=1`.

pub mod capture;
mod diff;
mod image;
pub mod report;
pub mod scenes;
pub mod sheets;

pub use diff::{ciede2000, diff, srgb_to_lab, Diff, Tolerance};
pub use image::Image;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// One capture: a window's layout and, if the target can render, its
/// pixels.
#[derive(Clone, PartialEq, Debug)]
pub struct Capture {
    /// The scene's name, which names its baseline files.
    pub name: String,
    /// The window's rendered frame dump (see [`crate::Tree::render`]).
    pub layout: String,
    /// The pixels, `None` where the target cannot render (headless, or a
    /// backend without in-process rendering).
    pub image: Option<Image>,
    /// Why there are no pixels, when there are none.
    pub no_image: Option<String>,
}

/// What comparing a capture with its baseline found.
#[derive(Clone, PartialEq, Debug)]
pub enum Outcome {
    /// Layout and pixels match.
    Pass,
    /// No baseline yet.
    New,
    /// The layout differs; pixels were not compared. Holds the changed
    /// lines, `-` for the baseline and `+` for the capture.
    LayoutChanged(String),
    /// The layout matches and the pixels differ beyond the tolerance (or
    /// within it: `failed` says which).
    Pixels(Diff),
    /// The layout matches but the capture has no pixels.
    NoPixels(String),
    /// The capture (or its baseline) is blank: nearly one colour, so
    /// nothing was drawn ([`Image::is_blank`]). Always a failure.
    Blank(String),
    /// The scene was requested but produced no capture (the child failed,
    /// crashed or hung). Always a failure.
    NotCaptured(String),
    /// No capture, failing exactly as the platform's list says
    /// ([`expected_failures`]): `failure` is `step <n> <kind>`.
    ExpectedFailure { failure: String, reason: String },
    /// Listed as a scene the platform cannot capture, but it captured: the
    /// entry (held here, as written) must be removed. Always a failure.
    UnexpectedPass(String),
    /// Not run natively: the scene is `headless-only`, for this reason
    /// ([`scenes::Scene::headless_only`]). Neither a pass nor a failure;
    /// the report lists it so a skipped scene is never taken for a
    /// captured one.
    Skipped(String),
}

impl Outcome {
    /// Whether this outcome would fail a gating run.
    pub fn failed(&self) -> bool {
        match self {
            Outcome::Pass
            | Outcome::New
            | Outcome::NoPixels(_)
            | Outcome::ExpectedFailure { .. }
            | Outcome::Skipped(_) => false,
            Outcome::LayoutChanged(_)
            | Outcome::Blank(_)
            | Outcome::NotCaptured(_)
            | Outcome::UnexpectedPass(_) => true,
            Outcome::Pixels(d) => d.failed,
        }
    }

    /// Whether the capture is not what its baseline holds: it differs
    /// beyond the tolerance, or there is no baseline. Blessing it would
    /// change a baseline file.
    pub fn changed(&self) -> bool {
        match self {
            Outcome::New | Outcome::LayoutChanged(_) => true,
            Outcome::Pixels(d) => d.failed,
            _ => false,
        }
    }

    /// Whether the capture was compared with a baseline (passing or not).
    pub fn compared(&self) -> bool {
        matches!(
            self,
            Outcome::Pass | Outcome::LayoutChanged(_) | Outcome::Pixels(_)
        )
    }

    /// Whether the harness itself failed (no capture, a blank one, or one
    /// the expected-failure list says cannot be taken): fails a run even
    /// where comparisons are report-only (D6).
    pub fn broken(&self) -> bool {
        matches!(
            self,
            Outcome::Blank(_) | Outcome::NotCaptured(_) | Outcome::UnexpectedPass(_)
        )
    }

    pub fn label(&self) -> &'static str {
        match self {
            Outcome::Pass => "pass",
            Outcome::New => "new",
            Outcome::LayoutChanged(_) => "layout changed",
            Outcome::Pixels(d) if d.failed => "pixels changed",
            Outcome::Pixels(_) => "pass (within tolerance)",
            Outcome::NoPixels(_) => "layout only",
            Outcome::Blank(_) => "BLANK CAPTURE",
            Outcome::NotCaptured(_) => "NOT CAPTURED",
            Outcome::ExpectedFailure { .. } => "expected failure",
            Outcome::UnexpectedPass(_) => "UNEXPECTED PASS",
            Outcome::Skipped(_) => "skipped",
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Outcome::Pass | Outcome::New => String::new(),
            Outcome::LayoutChanged(lines) => lines.clone(),
            Outcome::Pixels(d) => d.summary(),
            Outcome::NoPixels(why) | Outcome::Blank(why) | Outcome::NotCaptured(why) => why.clone(),
            Outcome::ExpectedFailure { failure, reason } => format!("{failure} — {reason}"),
            Outcome::UnexpectedPass(entry) => {
                format!("remove it from the expected-failure list (it was listed as: {entry})")
            }
            Outcome::Skipped(why) => format!("headless-only: {why}"),
        }
    }
}

/// A capture and its comparison.
#[derive(Clone, Debug)]
pub struct SceneResult {
    pub capture: Capture,
    pub baseline: Option<Image>,
    pub outcome: Outcome,
}

impl SceneResult {
    /// The row for a scene a native run skips (`headless-only`, `why`).
    pub fn skipped(name: &str, why: &str) -> Self {
        let mut result = Self::not_captured(name, format!("headless-only: {why}"));
        result.outcome = Outcome::Skipped(why.to_string());
        result
    }

    /// The row for a requested scene that produced no capture (the child
    /// failed, or wrote nothing): in the report like any other scene.
    pub fn not_captured(name: &str, why: String) -> Self {
        SceneResult {
            capture: Capture {
                name: name.to_string(),
                layout: String::new(),
                image: None,
                no_image: Some(why.clone()),
            },
            baseline: None,
            outcome: Outcome::NotCaptured(why),
        }
    }
}

/// The native scenes `platform` cannot capture yet: the `visual/<scene>`
/// entries of its expected-failure file, the one the conformance scenarios
/// are listed in (`tests/conformance/expected-fail/<platform>.txt`,
/// [`ExpectedFailures`](crate::conformance::ExpectedFailures)), by scene. A
/// name without its appearance (`.light`, `.dark`) covers both.
pub fn expected_failures(platform: &str) -> Result<crate::conformance::ExpectedFailures, String> {
    Ok(crate::conformance::platform_list(platform)?.scenes())
}

/// Every platform's listed scenes that are none of `names` (what an entry
/// may name: [`scenes::names`]), and every list that does not parse, one
/// line each. Checked by every run on every OS, headless included, so an
/// entry cannot outlive its scene.
pub fn list_problems(names: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for platform in crate::conformance::PLATFORMS {
        match expected_failures(platform) {
            Ok(list) => out.extend(unknown_scenes(platform, &list, names)),
            Err(e) => out.push(e),
        }
    }
    out
}

fn unknown_scenes(
    platform: &str,
    list: &crate::conformance::ExpectedFailures,
    names: &[String],
) -> Vec<String> {
    list.unknown(names)
        .into_iter()
        .map(|name| {
            format!(
                "tests/conformance/expected-fail/{platform}.txt lists {:?}, which is no scene",
                format!("{}{name}", crate::conformance::VISUAL_PREFIX)
            )
        })
        .collect()
}

/// The entry of `list` for the scene `name` (`<example>.<scene>.<appearance>`):
/// listed under its full name, or under its name without the appearance.
pub fn listed<'a>(
    list: &'a crate::conformance::ExpectedFailures,
    name: &str,
) -> Option<&'a crate::conformance::ExpectedFailure> {
    list.entries.get(name).or_else(|| {
        let (base, appearance) = name.rsplit_once('.')?;
        matches!(appearance, "light" | "dark")
            .then(|| list.entries.get(base))
            .flatten()
    })
}

/// How a scene's failure is recorded for the parent: `step <n> <kind>`, as
/// an expected-failure entry names it.
pub fn failure_record(error: &crate::ScenarioError) -> String {
    format!("step {} {}", error.step, error.kind)
}

/// The outcome of a scene that produced no capture: an expected failure
/// when `entry` lists exactly the recorded failure (`record`, from
/// [`failure_record`]), else not captured, saying how it differs.
pub fn uncaptured(
    entry: Option<&crate::conformance::ExpectedFailure>,
    record: Option<&str>,
    why: String,
) -> Outcome {
    let Some(entry) = entry else {
        return Outcome::NotCaptured(why);
    };
    match record {
        Some(record) if record.trim() == entry.failure() => Outcome::ExpectedFailure {
            failure: entry.failure(),
            reason: entry.reason.clone(),
        },
        Some(record) => Outcome::NotCaptured(format!(
            "{why} (listed as {}, but it failed at {})",
            entry.failure(),
            record.trim()
        )),
        None => Outcome::NotCaptured(format!(
            "{why} (listed as {}, but the scene failed before any step)",
            entry.failure()
        )),
    }
}

/// Whether a run fails on differences: `value` (`ALUMINIUM_VISUAL_GATE`)
/// when it says so (`1` or `0`), else headless runs do and native ones do
/// not. Headless layouts are deterministic, so any difference is a change;
/// native pixels are report-only (D6).
pub fn gates(headless: bool, value: Option<&str>) -> Result<bool, String> {
    match value {
        None | Some("") => Ok(headless),
        Some("1") => Ok(true),
        Some("0") => Ok(false),
        Some(other) => Err(format!(
            "ALUMINIUM_VISUAL_GATE={other:?}: use 1 (differences fail) or 0 (report-only)"
        )),
    }
}

/// The files in the baseline directory `dir` that are the baseline of no
/// scene in `scenes` (full names, `counter.light`): a renamed or removed
/// scene's, which nothing compares any more, or anything but a layout and,
/// where the run captures `pixels` (natively), a PNG. A headless run
/// captures no pixels, so an image there, even a known scene's, would be
/// compared with nothing. Sorted; empty if `dir` does not exist.
pub fn orphans(dir: &Path, scenes: &[String], pixels: bool) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|file| !file.starts_with('.'))
        .filter(|file| {
            let scene = file
                .strip_suffix(".layout.txt")
                .or_else(|| file.strip_suffix(".png").filter(|_| pixels));
            !scene.is_some_and(|scene| scenes.iter().any(|s| s == scene))
        })
        .collect();
    out.sort();
    out
}

/// Whether a visual run fails. Layout and pixel differences fail it only
/// when it `gate`s ([`gates`]). The harness's own failures always do: a scene with no capture or a blank one ([`Outcome::broken`]),
/// `errors` (a baseline or report that could not be written), and a run
/// that compared nothing. A gated run also fails on a scene with no
/// baseline ([`Outcome::New`] is not a pass) and when no scene was
/// actually compared with a baseline ([`Outcome::compared`]).
pub fn run_fails(results: &[SceneResult], errors: usize, bless: bool, gate: bool) -> bool {
    results.iter().any(|r| r.outcome.broken())
        || errors > 0
        || (results.is_empty() && !bless)
        || (gate
            && !bless
            && (results
                .iter()
                .any(|r| r.outcome.failed() || r.outcome == Outcome::New)
                || !results.iter().any(|r| r.outcome.compared())))
}

/// Ends a run in which every scene hangs. Each takes its whole time, so that the
/// job would run into its limit, and say nothing of them.
#[derive(Default)]
pub struct HungInARow(Vec<String>);

impl HungInARow {
    /// One scene, or two, may hang for a reason of their own.
    const LIMIT: usize = 3;

    /// The scene `name` has ended, or hung. Returns why the run has to stop.
    pub fn stops(&mut self, name: &str, hung: bool) -> Option<String> {
        if !hung {
            self.0.clear();
            return None;
        }
        self.0.push(name.to_string());
        (self.0.len() >= Self::LIMIT).then(|| {
            format!(
                "{} scenes in a row hung: {}",
                self.0.len(),
                self.0.join(", ")
            )
        })
    }
}

/// The file a run's report lists its scenes in ([`manifest`]).
pub const MANIFEST: &str = "manifest.txt";

/// What `tests/visual/bless-headless.sh` checks before it takes a report's
/// captures as baselines: the `revision` they were captured from, and every
/// one of `scenes` (the whole registry, whatever the run was filtered to)
/// with whether this run captured it. The count comes first, so a list cut
/// short shows.
///
/// ```text
/// revision 88ec191a3c0d13f4e3a3cd617a44b0e28d17d6b8
/// scenes 2
/// captured counter.light
/// missing counter.dark
/// changed counter.light
/// ```
///
/// After the list, a `changed <scene>` line for each captured scene that
/// differs from its baseline or has none ([`Outcome::changed`]): what the
/// rebaseline check (`.github/scripts/rebaseline-check.sh`) requires a
/// pull request with the `rebaseline` label to name.
pub fn manifest(revision: &str, scenes: &[String], results: &[SceneResult]) -> String {
    let mut out = format!("revision {revision}\nscenes {}\n", scenes.len());
    let captured = |scene: &String| {
        results.iter().any(|r| {
            r.capture.name == *scene && !r.outcome.broken() && !r.capture.layout.trim().is_empty()
        })
    };
    for scene in scenes {
        // Whether it was captured, not whether it matches its baseline: a
        // run that fails only on differences is the one to bless from.
        let state = if captured(scene) {
            "captured"
        } else {
            "missing"
        };
        out.push_str(&format!("{state} {scene}\n"));
    }
    for scene in scenes.iter().filter(|s| captured(s)) {
        if results
            .iter()
            .any(|r| r.capture.name == *scene && r.outcome.changed())
        {
            out.push_str(&format!("changed {scene}\n"));
        }
    }
    out
}

/// What [`repeated`] found: the captures that differ from the first
/// run's (a layout that is not byte for byte the same, or pixels beyond
/// the tolerance), and those whose pixels differ within it, one line each.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Repeat {
    pub different: Vec<String>,
    pub inexact: Vec<String>,
}

/// Capture `scenes` `runs` times with `capture(scene, directory)`, which
/// writes `<scene>.layout.txt` there and, natively, `<scene>.png`, and
/// compare every run with the first: layouts byte for byte, and pixels,
/// where the first run has them, with `tolerance` (a failing diff is a
/// difference; any other pixel that is not the same is `inexact`, which
/// the gate tolerates but a steady capture should not need). Every run
/// has a directory of its own under `dir`, so a capture that wrote
/// nothing is an error and not the previous run's file read again.
pub fn repeated(
    scenes: &[String],
    dir: &Path,
    runs: usize,
    tolerance: &Tolerance,
    mut capture: impl FnMut(&str, &Path) -> Result<(), String>,
) -> Result<Repeat, String> {
    let mut first: Vec<(String, Option<Image>)> = Vec::new();
    let mut found = Repeat::default();
    for run in 0..runs {
        let out = dir.join(format!("repeat{run}"));
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        // Fails where the directory exists: it would hold older captures.
        std::fs::create_dir(&out).map_err(|e| format!("{}: {e}", out.display()))?;
        for (index, scene) in scenes.iter().enumerate() {
            let failed = |e: String| format!("run {run}: {scene}: not captured: {e}");
            capture(scene, &out).map_err(failed)?;
            let layout = std::fs::read_to_string(out.join(format!("{scene}.layout.txt")))
                .map_err(|e| failed(format!("no layout was written: {e}")))?;
            let png = out.join(format!("{scene}.png"));
            let image = if png.exists() {
                Some(Image::load(&png).map_err(failed)?)
            } else {
                None
            };
            let Some((expected, pixels)) = first.get(index) else {
                first.push((layout, image));
                continue;
            };
            if *expected != layout {
                found
                    .different
                    .push(format!("run {run}: {scene}: layout differs from run 0"));
                continue;
            }
            match (pixels, &image) {
                (None, _) => {}
                (Some(_), None) => found.different.push(format!(
                    "run {run}: {scene}: no pixels, where run 0 has them"
                )),
                (Some(a), Some(b)) => {
                    let d = diff(a, b, tolerance);
                    if d.failed {
                        found.different.push(format!(
                            "run {run}: {scene}: pixels differ from run 0: {}",
                            d.summary()
                        ));
                    } else if a != b {
                        found.inexact.push(format!(
                            "run {run}: {scene}: pixels within the tolerance of run 0: {}",
                            d.summary()
                        ));
                    }
                }
            }
        }
    }
    Ok(found)
}

/// The runner image the baselines are keyed by: `ALUMINIUM_RUNNER_IMAGE`
/// (CI sets it from the pinned image, such as `macos-15-arm64`), else
/// `local-<os>-<arch>`, which is never committed. An error if the
/// variable is not a single directory name ([`check_image_name`]).
pub fn runner_image() -> Result<String, String> {
    let image = std::env::var("ALUMINIUM_RUNNER_IMAGE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("local-{}-{}", std::env::consts::OS, std::env::consts::ARCH));
    check_image_name(&image).map(|()| image)
}

/// A runner image names one directory (under the baselines and under
/// the harness's output): ASCII letters, digits, `.`, `_` and `-`, not
/// `.` or `..`, so it can neither be absolute nor climb out.
pub fn check_image_name(image: &str) -> Result<(), String> {
    let ok = !image.is_empty()
        && image != "."
        && image != ".."
        && image
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "runner image {image:?} is not a single directory name \
             (letters, digits, `.`, `_`, `-`)"
        ))
    }
}

/// The marker [`reset_output_dir`] leaves in a directory it owns.
const OWNED: &str = ".aluminium-visual-output";

/// Empty `dir` for a run's output and mark it as the harness's.
///
/// A directory with the marker is the harness's: it is emptied. One that
/// exists without it (an earlier run's output that a CI cache restored
/// before the marker existed, say) is emptied only if everything in it is
/// output this run writes itself ([`holds_only_outputs`]): a capture of one
/// of the `known` scenes, the report beside such captures, or the marker.
/// Anything else, a file of the user's among them, leaves the directory
/// untouched and is an error, so a wrong path never loses a file.
///
/// `known` is every output this run writes, as a path relative to `dir`
/// without its extension (`gallery.light`, `probe/probe.reduced-motion`,
/// `run0/tune.settings`).
pub fn reset_output_dir(dir: &Path, known: &[String]) -> Result<(), String> {
    if dir.exists() {
        if !dir.join(OWNED).is_file() && !holds_only_outputs(dir, known) {
            return Err(format!(
                "{} exists, is not marked as a visual-report directory and holds files this \
                 run does not write; not deleting it",
                dir.display()
            ));
        }
        std::fs::remove_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::write(dir.join(OWNED), "").map_err(|e| format!("{}: {e}", dir.display()))
}

/// The extensions of a scene's capture files.
const CAPTURE_FILES: [&str; 4] = [".png", ".layout.txt", ".no-image.txt", ".source.txt"];

/// The report files, written beside the captures.
const REPORT_FILES: [&str; 4] = ["index.html", "review.md", "review.json", MANIFEST];

/// Whether everything in `dir` is output the run writes: a capture file of
/// a `known` scene (an exact name, in a subdirectory only where a known
/// scene is), the marker, or a report file at the top beside at least one
/// such capture. A symlink, any other file or directory, or a report with
/// no captures makes it not the run's.
pub fn holds_only_outputs(dir: &Path, known: &[String]) -> bool {
    fn walk(dir: &Path, prefix: &str, known: &[String], captures: &mut usize) -> Option<usize> {
        let mut reports = 0;
        for entry in std::fs::read_dir(dir).ok()? {
            let entry = entry.ok()?;
            let kind = entry.file_type().ok()?;
            let name = entry.file_name().into_string().ok()?;
            let path = format!("{prefix}{name}");
            if kind.is_dir() {
                let inner = format!("{path}/");
                if !known.iter().any(|k| k.starts_with(&inner)) {
                    return None;
                }
                walk(&entry.path(), &inner, known, captures)?;
            } else if kind.is_file() {
                if prefix.is_empty() && (name == OWNED || REPORT_FILES.contains(&name.as_str())) {
                    reports += usize::from(name != OWNED);
                    continue;
                }
                let stem = CAPTURE_FILES
                    .iter()
                    .find_map(|ext| path.strip_suffix(ext))?;
                if !known.iter().any(|k| k == stem) {
                    return None;
                }
                *captures += 1;
            } else {
                return None;
            }
        }
        Some(reports)
    }
    let mut captures = 0;
    dir.is_dir()
        && walk(dir, "", known, &mut captures).is_some_and(|reports| reports == 0 || captures > 0)
}

/// `tests/visual/baselines/<runner image>` in the repository.
pub fn baseline_dir(runner_image: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/visual/baselines")
        .join(runner_image)
}

/// Compare `capture` with the baseline files in `dir` under `tolerance`.
pub fn compare(capture: Capture, dir: &Path, tolerance: &Tolerance) -> SceneResult {
    let layout_path = dir.join(format!("{}.layout.txt", capture.name));
    let image_path = dir.join(format!("{}.png", capture.name));
    // The capture is validated before any baseline is looked up, so a
    // broken capture is never reported as a new scene.
    if let Some(why) = capture_problem(&capture) {
        let outcome = match capture.image.as_ref().filter(|i| i.is_blank()) {
            Some(_) => Outcome::Blank(why),
            None => Outcome::NotCaptured(why),
        };
        return SceneResult {
            capture,
            baseline: None,
            outcome,
        };
    }
    let Ok(baseline_layout) = std::fs::read_to_string(&layout_path) else {
        return SceneResult {
            capture,
            baseline: None,
            outcome: Outcome::New,
        };
    };
    // A checkout may turn the baseline's line ends into CRLF (Git's
    // autocrlf on Windows); the layout is the same text.
    let baseline_layout = baseline_layout.replace("\r\n", "\n");
    let baseline = Image::load(&image_path).ok();
    if let Some(why) = baseline.as_ref().and_then(|i| blank_reason("baseline", i)) {
        return SceneResult {
            capture,
            baseline,
            outcome: Outcome::Blank(why),
        };
    }
    if let Some(diff) = layout_diff(&baseline_layout, &capture.layout) {
        let outcome = Outcome::LayoutChanged(diff);
        return SceneResult {
            capture,
            baseline,
            outcome,
        };
    }
    let outcome = match (&capture.image, &baseline) {
        // A layout-only baseline (the headless reference's), matched.
        (None, None) => Outcome::Pass,
        (None, Some(_)) => Outcome::NoPixels(
            capture
                .no_image
                .clone()
                .unwrap_or_else(|| "the target cannot render".into()),
        ),
        (Some(_), None) => Outcome::New,
        (Some(actual), Some(base)) => {
            let d = diff(base, actual, tolerance);
            if d.differing == 0 && d.size_mismatch.is_none() {
                Outcome::Pass
            } else {
                Outcome::Pixels(d)
            }
        }
    };
    SceneResult {
        capture,
        baseline,
        outcome,
    }
}

/// Write `capture` as the baseline in `dir`.
pub fn bless(capture: &Capture, dir: &Path) -> Result<(), String> {
    if let Some(why) = capture_problem(capture) {
        return Err(format!("{}: {why}; not blessing it", capture.name));
    }
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let layout_path = dir.join(format!("{}.layout.txt", capture.name));
    std::fs::write(&layout_path, &capture.layout)
        .map_err(|e| format!("{}: {e}", layout_path.display()))?;
    if let Some(image) = &capture.image {
        image.save(&dir.join(format!("{}.png", capture.name)))?;
    }
    Ok(())
}

/// What makes a capture unusable, checked before any baseline: a blank
/// image (one colour, as a window whose content never drew), or a layout
/// with no window and widgets in it.
pub fn capture_problem(capture: &Capture) -> Option<String> {
    if let Some(why) = capture
        .image
        .as_ref()
        .and_then(|i| blank_reason("capture", i))
    {
        return Some(why);
    }
    let mut lines = capture.layout.lines();
    let has_window = lines.any(|l| l.starts_with("window "));
    let has_widget = has_window && lines.any(|l| l.starts_with("  "));
    (!has_widget).then(|| {
        format!(
            "the capture has no layout (a window with widgets): {:?}",
            capture.layout
        )
    })
}

fn blank_reason(what: &str, image: &Image) -> Option<String> {
    image.is_blank().then(|| {
        format!(
            "the {what} is blank: {:.2}% of its pixels are one colour",
            image.dominant_share() * 100.0
        )
    })
}

/// Where two layouts differ, `None` where they do not. Widget ids are only
/// names: a widget made earlier shifts the ids of all the later ones. So a
/// line whose ids are the only difference is the same, as long as each id
/// stands for one other id throughout, and no two for the same. What a layout
/// does not print is not compared: a widget that moved from one pane of a
/// split view to another, at the same place in it, is not seen.
pub fn layout_diff(old: &str, new: &str) -> Option<String> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let (mut to, mut from) = (HashMap::new(), HashMap::new());
    let mut out = String::new();
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i), b.get(i));
        // The snapshots of an example hold several apps' trees, each with
        // ids of its own.
        if x.is_some_and(|x| x.starts_with("## ")) {
            to.clear();
            from.clear();
        }
        let same = match (x.map(|x| split_id(x)), y.map(|y| split_id(y))) {
            (Some((x, None)), Some((y, None))) => x == y,
            (Some((x, Some((was, x_rest)))), Some((y, Some((is, y_rest))))) => {
                x == y
                    && x_rest == y_rest
                    && *to.entry(was).or_insert(is) == is
                    && *from.entry(is).or_insert(was) == was
            }
            _ => false,
        };
        if same {
            continue;
        }
        for (sign, line) in [('-', x), ('+', y)] {
            if let Some(line) = line {
                out.push_str(&format!("{sign}{line}\n"));
            }
        }
    }
    (!out.is_empty()).then_some(out)
}

/// A line of a layout before, at and after its widget's id: the number after
/// the first word of an indented line (`  Button #12 "Save" …`). A colour
/// (`platform accent #007AFF`), or a text with a number in it, is none.
fn split_id(line: &str) -> (&str, Option<(&str, &str)>) {
    let word = line.trim_start_matches(' ');
    let id = line.starts_with(' ').then(|| {
        let (kind, rest) = word.split_once(" #")?;
        let digits = rest.find(|c: char| !c.is_ascii_digit());
        let (id, rest) = rest.split_at(digits.unwrap_or(rest.len()));
        let is_id = !id.is_empty()
            && (rest.is_empty() || rest.starts_with(' '))
            && kind.chars().all(char::is_alphanumeric);
        is_id.then(|| (&line[..line.len() - id.len() - rest.len()], (id, rest)))
    });
    match id.flatten() {
        Some((before, id)) => (before, Some(id)),
        None => (line, None),
    }
}

/// A cell grid's cells as a capture's layout lists them: the size, the
/// cursor and the selection, then each row's text and its paints (runs of
/// `id×count`), then what each paint id draws.
pub fn cells_layout(
    id: aluminium_core::WidgetId,
    cells: &aluminium_core::inspect::CellsSnapshot,
) -> String {
    use aluminium_core::protocol::{CellPaint, ColorValue, Underline};
    use std::fmt::Write as _;
    let mut out = String::new();
    let (columns, rows) = cells.size;
    let _ = writeln!(out, "  cells {id} {columns}x{rows} top {}", cells.top_line);
    match cells.cursor {
        Some(c) => {
            let _ = writeln!(
                out,
                "    cursor {},{} {:?}{}{}",
                c.row,
                c.column,
                c.shape,
                if c.wide { " wide" } else { "" },
                if c.blink { " blink" } else { "" }
            );
        }
        None => out.push_str("    cursor hidden\n"),
    }
    if !cells.selection.is_empty() {
        let spans: Vec<String> = cells
            .selection
            .iter()
            .map(|s| format!("{},{}+{}", s.row, s.first, s.count))
            .collect();
        let _ = writeln!(out, "    selection {}", spans.join(" "));
    }
    for (row, (text, paints)) in cells.rows.iter().zip(&cells.paints).enumerate() {
        let mut runs: Vec<(u32, usize)> = Vec::new();
        for &p in paints {
            match runs.last_mut() {
                Some((id, n)) if *id == p => *n += 1,
                _ => runs.push((p, 1)),
            }
        }
        let runs: Vec<String> = runs.iter().map(|(p, n)| format!("{p}×{n}")).collect();
        let _ = writeln!(
            out,
            "    row {row} {:?} {}",
            text.trim_end_matches(' '),
            runs.join(" ")
        );
    }
    let colour = |c: &ColorValue| match c {
        ColorValue::Rgba(c) => format!("#{:02x}{:02x}{:02x}{:02x}", c.r, c.g, c.b, c.a),
        other => format!("{other:?}"),
    };
    for (id, paint) in &cells.paint_table {
        let CellPaint {
            foreground,
            background,
            bold,
            italic,
            underline,
            strikethrough,
            ..
        } = paint;
        let mut line = format!("    paint {id} {}", colour(foreground));
        if let Some(b) = background {
            let _ = write!(line, " on {}", colour(b));
        }
        for (on, name) in [
            (*bold, "bold"),
            (*italic, "italic"),
            (*strikethrough, "strike"),
        ] {
            if on {
                let _ = write!(line, " {name}");
            }
        }
        if *underline != Underline::None {
            let _ = write!(line, " underline {underline:?}");
        }
        out.push_str(&line);
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capture(layout: &str, image: Option<Image>) -> Capture {
        Capture {
            name: "scene".into(),
            layout: layout.into(),
            image,
            no_image: None,
        }
    }

    /// A headless-only scene in a native run is skipped: listed with its
    /// reason, neither a failure nor a capture, and not a pass the
    /// manifest could take for one.
    #[test]
    fn a_skipped_scene_is_listed_but_neither_fails_nor_counts_as_captured() {
        let skipped = SceneResult::skipped("gallery.tables.light", "no native table yet");
        assert_eq!(
            skipped.outcome,
            Outcome::Skipped("no native table yet".into())
        );
        assert_eq!(skipped.outcome.label(), "skipped");
        assert_eq!(
            skipped.outcome.detail(),
            "headless-only: no native table yet"
        );
        assert!(!skipped.outcome.failed() && !skipped.outcome.broken());
        assert!(!skipped.outcome.changed() && !skipped.outcome.compared());
        assert!(!run_fails(std::slice::from_ref(&skipped), 0, false, false));
        let manifest = manifest("abc", &["gallery.tables.light".into()], &[skipped]);
        assert!(
            manifest.contains("missing gallery.tables.light"),
            "{manifest}"
        );
    }

    #[test]
    fn layout_is_compared_before_pixels() {
        let dir = std::env::temp_dir().join(format!("alu-visual-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let image = content();
        let base = capture(
            "window 1 \"w\" 10x10\n  Button #1 [0,0 10x10]\n",
            Some(image.clone()),
        );
        assert_eq!(
            compare(base.clone(), &dir, &Tolerance::default()).outcome,
            Outcome::New
        );
        bless(&base, &dir).unwrap();
        assert_eq!(
            compare(base.clone(), &dir, &Tolerance::default()).outcome,
            Outcome::Pass
        );
        // A moved frame with identical pixels is still a layout failure.
        let moved = capture(
            "window 1 \"w\" 10x10\n  Button #1 [1,0 10x10]\n",
            Some(image.clone()),
        );
        let result = compare(moved, &dir, &Tolerance::default());
        assert!(
            matches!(&result.outcome, Outcome::LayoutChanged(d) if d.contains("+  Button #1 [1,0"))
        );
        assert!(result.outcome.failed());
        // Same layout, different pixels: a pixel comparison.
        let mut changed = image.clone();
        changed.fill_rect(5, 0, 5, 5, [0, 0, 0, 255]);
        let result = compare(
            capture(
                "window 1 \"w\" 10x10\n  Button #1 [0,0 10x10]\n",
                Some(changed),
            ),
            &dir,
            &Tolerance::default(),
        );
        assert!(matches!(&result.outcome, Outcome::Pixels(d) if d.failed));
        // Same layout, no pixels: reported, not failed.
        let result = compare(
            capture("window 1 \"w\" 10x10\n  Button #1 [0,0 10x10]\n", None),
            &dir,
            &Tolerance::default(),
        );
        assert!(matches!(result.outcome, Outcome::NoPixels(_)) && !result.outcome.failed());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The numbers of the ids are names only; anything else is a difference.
    #[test]
    fn a_layout_is_the_same_with_other_ids() {
        let old = "platform accent #112233\nwindow 1 \"w\" 9x9\n  Surface #2 [0,0 9x9]\n    \
                   Label #3 \"#3\" [0,0 4x4]\n    CellGrid #5 [4,4 4x4] focused\n  \
                   cells #5 1x1 top 0\n    paint 3 #33445566\n";
        let renamed = old
            .replace("Surface #2", "Surface #12")
            .replace("Label #3", "Label #2")
            .replace("#5 ", "#13 ");
        assert_ne!(old, renamed);
        assert_eq!(layout_diff(old, old), None);
        assert_eq!(layout_diff(old, &renamed), None);
        for (from, to, line) in [
            (
                "[4,4 4x4]",
                "[4,5 4x4]",
                "+    CellGrid #13 [4,5 4x4] focused",
            ),
            // Texts and colours are what they say, numbers or not.
            ("\"#3\"", "\"#4\"", "+    Label #2 \"#4\" [0,0 4x4]"),
            ("#112233", "#112234", "+platform accent #112234"),
            ("#33445566", "#33445567", "+    paint 3 #33445567"),
            // One id for two widgets, and two for one.
            ("Label #2 ", "Label #12 ", "+    Label #12 \"#3\" [0,0 4x4]"),
            ("cells #13 ", "cells #14 ", "+  cells #14 1x1 top 0"),
            ("Label #2 ", "Image #2 ", "+    Image #2 \"#3\" [0,0 4x4]"),
        ] {
            assert!(renamed.contains(from));
            let diff = layout_diff(old, &renamed.replace(from, to));
            let diff = diff.unwrap_or_else(|| panic!("{from} to {to} is no difference"));
            let new: Vec<_> = diff.lines().filter(|l| l.starts_with('+')).collect();
            assert_eq!(new, [line]);
        }
        // A widget more, whatever its id.
        let more = renamed.replace("  cells", "  Label #20 [0,0 1x1]\n  cells");
        assert!(layout_diff(old, &more).is_some());
        assert!(layout_diff(&more, old).is_some());
    }

    /// A baseline from before the ids changed still holds.
    #[test]
    fn a_baseline_with_other_ids_passes() {
        let dir = std::env::temp_dir().join(format!("alu-visual-ids-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let layout = "window 1 \"w\" 10x10\n  Button #1 [0,0 10x10]\n";
        bless(&capture(layout, Some(content())), &dir).unwrap();
        let now = capture(&layout.replace("#1", "#2"), Some(content()));
        let result = compare(now, &dir, &Tolerance::default());
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(result.outcome, Outcome::Pass);
    }

    /// A listed scene's missing capture is expected only with the listed
    /// failure; the appearance-free name covers both appearances.
    #[test]
    fn a_listed_scene_fails_only_as_listed() {
        let list = crate::conformance::ExpectedFailures::parse(
            "notes.alert: step 2 missing-hook hold_next_alert — no alert hold (owner WS-7)\n\
             notes.search.dark: step 1 missing-hook type_in_toolbar_search — no hook (owner WS-6)\n",
        )
        .unwrap();
        let alert = listed(&list, "notes.alert.light").expect("covers light");
        assert_eq!(listed(&list, "notes.alert.dark"), Some(alert));
        assert!(listed(&list, "notes.search.light").is_none());
        assert!(listed(&list, "notes.search.dark").is_some());
        assert!(listed(&list, "notes.other.light").is_none());

        let expected = uncaptured(
            Some(alert),
            Some("step 2 missing-hook hold_next_alert\n"),
            "exited 1".into(),
        );
        assert_eq!(
            expected,
            Outcome::ExpectedFailure {
                failure: "step 2 missing-hook hold_next_alert".into(),
                reason: "no alert hold (owner WS-7)".into(),
            }
        );
        assert!(!expected.broken() && !expected.failed());
        assert!(!run_fails(
            &[SceneResult {
                outcome: expected,
                ..SceneResult::not_captured("notes.alert.light", String::new())
            }],
            0,
            false,
            false
        ));
        // Another step, another kind, or no step at all: not captured.
        for record in [
            Some("step 3 missing-hook hold_next_alert"),
            Some("step 2 expectation"),
            None,
        ] {
            let outcome = uncaptured(Some(alert), record, "exited 1".into());
            assert!(outcome.broken(), "{outcome:?}");
            assert!(outcome.detail().contains("listed as step 2"), "{outcome:?}");
        }
        // Unlisted: not captured, whatever failed.
        assert_eq!(
            uncaptured(None, Some("step 2 expectation"), "exited 1".into()),
            Outcome::NotCaptured("exited 1".into())
        );
    }

    /// Every platform's checked-in list parses and names only real scenes.
    #[test]
    fn every_platforms_visual_list_parses() {
        assert_eq!(
            list_problems(&scenes::names().unwrap()),
            Vec::<String>::new()
        );
    }

    /// A scene that does not exist is a problem, whole-name or without its
    /// appearance; and a listed scene that captured fails any run.
    #[test]
    fn an_unknown_scene_and_an_unexpected_pass_fail() {
        let names = scenes::names().unwrap();
        let list = crate::conformance::ExpectedFailures::parse(
            "visual/theme: step 0 expectation — x (owner WS-7)\n\
             visual/theme.tokens.dark: step 0 expectation — x (owner WS-7)\n\
             visual/settings.light: step 0 expectation — x (owner WS-7)\n\
             visual/theme.no-such-scene: step 0 expectation — x (owner WS-7)\n",
        )
        .unwrap()
        .scenes();
        assert_eq!(
            unknown_scenes("linux", &list, &names),
            ["tests/conformance/expected-fail/linux.txt lists \
              \"visual/theme.no-such-scene\", which is no scene"]
        );
        let passed = SceneResult {
            capture: capture("a", None),
            baseline: None,
            outcome: Outcome::UnexpectedPass(list.entries["theme"].to_string()),
        };
        assert!(passed.outcome.detail().contains("x (owner WS-7)"));
        assert!(run_fails(&[passed], 0, false, false));
    }

    #[test]
    fn headless_runs_gate_and_native_ones_report_unless_told() {
        for (headless, value, gate) in [
            (true, None, true),
            (true, Some(""), true),
            (true, Some("0"), false),
            (false, None, false),
            (false, Some("0"), false),
            (false, Some("1"), true),
        ] {
            assert_eq!(gates(headless, value), Ok(gate), "{headless} {value:?}");
        }
        assert!(gates(true, Some("no")).is_err());
    }

    #[test]
    fn a_baseline_of_no_scene_is_an_orphan() {
        let dir = std::env::temp_dir().join(format!("alu-visual-orphans-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let scenes = ["a.light".to_string(), "a.dark".to_string()];
        assert_eq!(orphans(&dir, &scenes, false), Vec::<String>::new());
        std::fs::create_dir_all(&dir).unwrap();
        for file in [
            "a.light.layout.txt",
            "a.light.png",
            "a.gone.light.layout.txt",
            "notes.md",
        ] {
            std::fs::write(dir.join(file), "").unwrap();
        }
        assert_eq!(
            orphans(&dir, &scenes, false),
            ["a.gone.light.layout.txt", "a.light.png", "notes.md"]
        );
        // Natively a known scene's image is its pixel baseline.
        std::fs::write(dir.join("a.gone.light.png"), "").unwrap();
        assert_eq!(
            orphans(&dir, &scenes, true),
            ["a.gone.light.layout.txt", "a.gone.light.png", "notes.md"]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Astra's reproduction: a capture that succeeds without writing a
    /// layout in the second run read the first run's file again and passed.
    #[test]
    fn a_repeated_run_reads_only_its_own_captures() {
        let dir = std::env::temp_dir().join(format!("alu-visual-repeat-{}", std::process::id()));
        let scenes = ["a.light".to_string()];
        let runs = |write: &dyn Fn(usize) -> Option<&'static str>| {
            let _ = std::fs::remove_dir_all(&dir);
            let mut run = 0;
            let result = repeated(&scenes, &dir, 3, &Tolerance::default(), |scene, out| {
                if let Some(layout) = write(run) {
                    std::fs::write(out.join(format!("{scene}.layout.txt")), layout).unwrap();
                }
                run += 1;
                Ok(())
            });
            let _ = std::fs::remove_dir_all(&dir);
            result.map(|r| r.different)
        };
        assert_eq!(runs(&|_| Some("same")), Ok(Vec::new()));
        let error = runs(&|run| (run != 1).then_some("same")).expect_err("run 1 wrote nothing");
        assert!(
            error.starts_with("run 1: a.light: not captured: no layout was written"),
            "{error}"
        );
        assert_eq!(
            runs(&|run| Some(if run == 2 { "other" } else { "same" })),
            Ok(vec!["run 2: a.light: layout differs from run 0".to_string()])
        );
    }

    /// Natively the pixels are compared too: a run whose pixels fail the
    /// tolerance against the first differs, one within it is inexact, and
    /// one with no pixels where the first had them differs.
    #[test]
    fn a_repeated_run_compares_pixels_with_the_first() {
        let dir = std::env::temp_dir().join(format!("alu-visual-repeat-px-{}", std::process::id()));
        let scenes = ["a.light".to_string()];
        let runs = |pixels: &dyn Fn(usize) -> Option<Image>| {
            let _ = std::fs::remove_dir_all(&dir);
            let mut run = 0;
            let result = repeated(&scenes, &dir, 2, &Tolerance::default(), |scene, out| {
                std::fs::write(out.join(format!("{scene}.layout.txt")), "same").unwrap();
                if let Some(image) = pixels(run) {
                    image.save(&out.join(format!("{scene}.png"))).unwrap();
                }
                run += 1;
                Ok(())
            });
            let _ = std::fs::remove_dir_all(&dir);
            result.unwrap()
        };
        let base = content();
        assert_eq!(runs(&|_| Some(base.clone())), Repeat::default());
        let mut faint = base.clone();
        let [r, g, b, a] = faint.pixel(5, 5);
        faint.set_pixel(5, 5, [r.saturating_sub(1), g, b, a]);
        let found = runs(&|run| {
            Some(if run == 1 {
                faint.clone()
            } else {
                base.clone()
            })
        });
        assert!(found.different.is_empty(), "{found:?}");
        assert_eq!(found.inexact.len(), 1, "{found:?}");
        let mut moved = base.clone();
        moved.fill_rect(0, 0, 10, 10, [0, 0, 0, 255]);
        let found = runs(&|run| {
            Some(if run == 1 {
                moved.clone()
            } else {
                base.clone()
            })
        });
        assert!(
            found.different[0].contains("pixels differ from run 0"),
            "{found:?}"
        );
        let found = runs(&|run| (run == 0).then(|| base.clone()));
        assert!(found.different[0].contains("no pixels"), "{found:?}");
    }

    /// A differing scene was captured (its run is the one to bless from); a
    /// broken one, one that did not run and one with no layout were not.
    #[test]
    fn the_manifest_lists_every_scene_and_whether_it_was_captured() {
        let result = |name: &str, layout: &str, outcome| SceneResult {
            capture: Capture {
                name: name.into(),
                ..capture(layout, None)
            },
            baseline: None,
            outcome,
        };
        let scenes = ["same", "changed", "new", "broken", "empty", "filtered"].map(String::from);
        let results = [
            result("same", "x", Outcome::Pass),
            result("changed", "x", Outcome::LayoutChanged(String::new())),
            result("new", "x", Outcome::New),
            result("broken", "x", Outcome::NotCaptured(String::new())),
            result("empty", "\n", Outcome::New),
        ];
        assert_eq!(
            manifest("abc", &scenes, &results),
            "revision abc\nscenes 6\ncaptured same\ncaptured changed\ncaptured new\n\
             missing broken\nmissing empty\nmissing filtered\nchanged changed\nchanged new\n"
        );
    }

    /// A 10×10 white image with a black bar: not blank.
    #[test]
    fn a_run_stops_at_the_third_scene_in_a_row_that_hangs() {
        let mut hung = HungInARow::default();
        // One that hangs, and two in a row, go on; so does any other failure.
        for (name, hangs) in [
            ("a", true),
            ("b", false),
            ("c", true),
            ("d", true),
            ("e", false),
        ] {
            assert_eq!(hung.stops(name, hangs), None, "{name}");
        }
        assert_eq!(hung.stops("f", true), None);
        assert_eq!(hung.stops("g", true), None);
        let why = hung.stops("h", true);
        assert_eq!(why.as_deref(), Some("3 scenes in a row hung: f, g, h"));
    }

    #[test]
    fn a_run_fails_on_missing_or_blank_scenes_and_on_nothing_compared() {
        let pass = SceneResult {
            capture: capture("a", Some(content())),
            baseline: None,
            outcome: Outcome::Pass,
        };
        let changed = SceneResult {
            outcome: Outcome::LayoutChanged(String::new()),
            ..pass.clone()
        };
        let missing = SceneResult::not_captured("b", "the child wrote nothing".into());
        assert_eq!(missing.outcome.label(), "NOT CAPTURED");
        assert!(!run_fails(std::slice::from_ref(&pass), 0, false, false));
        // Differences are report-only unless gating.
        assert!(!run_fails(std::slice::from_ref(&changed), 0, false, false));
        assert!(run_fails(&[changed], 0, false, true));
        // A scene that produced no capture fails even when not gating.
        assert!(run_fails(&[pass.clone(), missing], 0, false, false));
        // Blessing compares nothing on purpose, gated or not.
        assert!(!run_fails(&[], 0, true, true));
        assert!(run_fails(&[], 1, true, true));
        // So does a run that compared nothing, and a harness error.
        assert!(run_fails(&[], 0, false, false));
        assert!(run_fails(std::slice::from_ref(&pass), 1, false, false));
        // Gated, a scene with no baseline fails: "new" is not a pass.
        let new = SceneResult {
            outcome: Outcome::New,
            ..pass.clone()
        };
        assert!(!run_fails(std::slice::from_ref(&new), 0, false, false));
        assert!(run_fails(&[pass.clone(), new], 0, false, true));
        // Gated, a run where no scene was compared with a baseline fails.
        let layout_only = SceneResult {
            outcome: Outcome::NoPixels("cannot render".into()),
            ..pass.clone()
        };
        assert!(!run_fails(
            std::slice::from_ref(&layout_only),
            0,
            false,
            false
        ));
        assert!(run_fails(
            std::slice::from_ref(&layout_only),
            0,
            false,
            true
        ));
        assert!(!run_fails(&[pass, layout_only], 0, false, true));
    }

    /// Astra's reproduction (round 2): a solid-black capture with no
    /// baseline came back "new", because the missing baseline returned
    /// before the capture was checked. So did a capture with no layout.
    #[test]
    fn a_broken_capture_fails_before_any_baseline_is_looked_up() {
        let dir = std::env::temp_dir().join(format!("alu-visual-none-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let black = capture(
            "window 1 \"w\" 10x10\n  Button #1 [0,0 10x10]\n",
            Some(Image::filled(10, 10, [0, 0, 0, 255])),
        );
        let result = compare(black, &dir, &Tolerance::default());
        assert!(
            matches!(result.outcome, Outcome::Blank(_)),
            "{:?}",
            result.outcome
        );
        for layout in [
            "",
            "platform accent not reported\n",
            "window 1 \"w\" 10x10\n",
        ] {
            let result = compare(
                capture(layout, Some(content())),
                &dir,
                &Tolerance::default(),
            );
            assert!(
                matches!(result.outcome, Outcome::NotCaptured(_)),
                "{layout:?}: {:?}",
                result.outcome
            );
            assert!(result.outcome.broken());
            assert!(bless(&capture(layout, Some(content())), &dir).is_err());
        }
        assert!(!dir.exists(), "nothing was blessed");
    }

    fn content() -> Image {
        let mut image = Image::filled(10, 10, [255, 255, 255, 255]);
        image.fill_rect(0, 0, 3, 10, [0, 0, 0, 255]);
        image
    }

    #[test]
    fn a_blank_capture_or_baseline_fails_and_is_never_blessed() {
        let dir = std::env::temp_dir().join(format!("alu-visual-blank-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // An all-black window (a glass backdrop with nothing drawn).
        let black = capture(
            "window 1 \"w\" 10x10\n  Button #1 [0,0 10x10]\n",
            Some(Image::filled(10, 10, [0, 0, 0, 255])),
        );
        assert!(bless(&black, &dir).is_err());
        let good = capture(
            "window 1 \"w\" 10x10\n  Button #1 [0,0 10x10]\n",
            Some(content()),
        );
        bless(&good, &dir).unwrap();
        let result = compare(black.clone(), &dir, &Tolerance::default());
        assert!(
            matches!(result.outcome, Outcome::Blank(_)),
            "{:?}",
            result.outcome
        );
        assert!(result.outcome.failed() && result.outcome.broken());
        // A blank baseline committed earlier fails a good capture too.
        black
            .image
            .as_ref()
            .unwrap()
            .save(&dir.join("scene.png"))
            .unwrap();
        let result = compare(good, &dir, &Tolerance::default());
        assert!(
            matches!(result.outcome, Outcome::Blank(_)),
            "{:?}",
            result.outcome
        );
        // Near-uniform counts: 99.6% one colour is blank, 99% is not.
        let mut nearly = Image::filled(100, 100, [30, 30, 30, 255]);
        nearly.fill_rect(0, 0, 4, 10, [200, 200, 200, 255]);
        assert!(nearly.is_blank());
        nearly.fill_rect(0, 0, 10, 10, [200, 200, 200, 255]);
        assert!(!nearly.is_blank());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_crlf_checkout_of_a_layout_baseline_still_matches() {
        let dir = std::env::temp_dir().join(format!("alu-visual-crlf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("scene.layout.txt"),
            "window 1\r\n  Button #1 [0,0 10x10]\r\n",
        )
        .unwrap();
        let result = compare(
            capture("window 1\n  Button #1 [0,0 10x10]\n", None),
            &dir,
            &Tolerance::default(),
        );
        assert_eq!(result.outcome, Outcome::Pass);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn local_runner_images_are_named_as_such() {
        if std::env::var_os("ALUMINIUM_RUNNER_IMAGE").is_none() {
            assert!(runner_image().unwrap().starts_with("local-"));
        }
    }

    #[test]
    fn a_runner_image_is_one_directory_name() {
        for good in [
            "macos-26",
            "ubuntu-26.04",
            "windows-2025",
            "local-macos-aarch64",
        ] {
            assert!(check_image_name(good).is_ok(), "{good}");
        }
        for bad in ["", ".", "..", "/tmp", "../..", "a/b", "a\\b", "C:", "x y"] {
            assert!(check_image_name(bad).is_err(), "{bad:?} accepted");
        }
    }

    /// The outputs the tests' runs write.
    fn known() -> Vec<String> {
        [
            "gallery.light",
            "theme.dark",
            "probe/probe.reduced-motion",
            "run0/tune.settings",
        ]
        .map(String::from)
        .to_vec()
    }

    #[test]
    fn output_cleanup_deletes_only_a_directory_it_owns() {
        let root = std::env::temp_dir().join(format!("alu-visual-own-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // Someone else's directory: refused, and its file survives.
        let foreign = root.join("foreign");
        std::fs::create_dir_all(&foreign).unwrap();
        std::fs::write(foreign.join("keep.txt"), "x").unwrap();
        assert!(reset_output_dir(&foreign, &known()).is_err());
        assert!(foreign.join("keep.txt").is_file());
        // The harness's own: emptied and re-marked.
        let own = root.join("own");
        reset_output_dir(&own, &known()).unwrap();
        std::fs::write(own.join("old.png"), "x").unwrap();
        reset_output_dir(&own, &known()).unwrap();
        assert!(!own.join("old.png").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// CI on PR #35: a pull request restores main's cache, whose
    /// `target/visual/<image>` held an earlier run's captures without the
    /// marker, and the harness refused to start. Such a directory holds
    /// only this run's outputs, so it is replaced; a directory with
    /// anything else in it is not.
    #[test]
    fn a_markerless_output_dir_from_a_restored_cache_is_replaced() {
        let root = std::env::temp_dir().join(format!("alu-visual-stale-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let stale = root.join("headless-linux");
        std::fs::create_dir_all(stale.join("probe")).unwrap();
        std::fs::create_dir_all(stale.join("run0")).unwrap();
        for file in [
            "gallery.light.layout.txt",
            "gallery.light.no-image.txt",
            "theme.dark.png",
            "index.html",
            "probe/probe.reduced-motion.layout.txt",
            "run0/tune.settings.png",
        ] {
            std::fs::write(stale.join(file), "x").unwrap();
        }
        assert!(!stale.join(OWNED).exists());
        reset_output_dir(&stale, &known()).unwrap();
        assert!(stale.join(OWNED).is_file());
        assert!(!stale.join("theme.dark.png").exists());
        assert!(!stale.join("probe").exists());
        // A stray file anywhere, even nested, keeps it someone else's.
        for stray in ["notes.txt", "probe/keep.rs", "Cargo.toml"] {
            let dir = root.join("mixed");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("probe")).unwrap();
            std::fs::write(dir.join("gallery.light.png"), "x").unwrap();
            std::fs::write(dir.join(stray), "x").unwrap();
            assert!(reset_output_dir(&dir, &known()).is_err(), "{stray} deleted");
            assert!(dir.join(stray).is_file());
        }
        // Too deep, or a directory no scene writes into.
        let deep = root.join("deep");
        std::fs::create_dir_all(deep.join("a/b/c")).unwrap();
        std::fs::write(deep.join("a/b/c/x.png"), "x").unwrap();
        assert!(reset_output_dir(&deep, &known()).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Astra's round-1 probe on #42: an unmarked directory holding only
    /// `family.png` was emptied, and the old allow-list also took an
    /// `index.html` alone or a directory of any PNGs. Only this run's own
    /// outputs are recognised now.
    #[test]
    fn unmarked_user_files_are_never_deleted() {
        let root = std::env::temp_dir().join(format!("alu-visual-user-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let cases: [&[&str]; 4] = [
            &["family.png"],
            &["index.html"],
            &["holiday/beach.png", "holiday/sunset.png"],
            &["review.md", "notes.layout.txt"],
        ];
        for (i, files) in cases.iter().enumerate() {
            let dir = root.join(format!("case{i}"));
            for file in *files {
                let path = dir.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(&path, "x").unwrap();
            }
            assert!(reset_output_dir(&dir, &known()).is_err(), "{files:?} taken");
            for file in *files {
                assert!(dir.join(file).is_file(), "{file} deleted");
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
