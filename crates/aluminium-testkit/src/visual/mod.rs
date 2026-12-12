//! Visual snapshots: window captures compared with per-runner-image
//! baselines (`DESIGN_SYSTEM.md` §9.2).
//!
//! A scenario takes a capture with [`Step::Capture`](crate::Step::Capture).
//! The target returns the window's layout (its rendered frame dump) and,
//! where the backend can render in process, its pixels ([`Capture`]).
//! [`compare`] then applies the tolerance policy:
//!
//! 1. **Layout first.** The capture's layout must equal the baseline's
//!    exactly; a moved frame is a layout failure, reported as such, and the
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

mod diff;
mod image;
pub mod report;

pub use diff::{ciede2000, diff, srgb_to_lab, Diff, Tolerance};
pub use image::Image;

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
}

impl Outcome {
    /// Whether this outcome would fail a gating run.
    pub fn failed(&self) -> bool {
        match self {
            Outcome::Pass | Outcome::New | Outcome::NoPixels(_) => false,
            Outcome::LayoutChanged(_) => true,
            Outcome::Pixels(d) => d.failed,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Outcome::Pass => "pass",
            Outcome::New => "new",
            Outcome::LayoutChanged(_) => "layout changed",
            Outcome::Pixels(d) if d.failed => "pixels changed",
            Outcome::Pixels(_) => "pass (within tolerance)",
            Outcome::NoPixels(_) => "layout only",
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Outcome::Pass | Outcome::New => String::new(),
            Outcome::LayoutChanged(lines) => lines.clone(),
            Outcome::Pixels(d) => d.summary(),
            Outcome::NoPixels(why) => why.clone(),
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

/// The runner image the baselines are keyed by: `ALUMINIUM_RUNNER_IMAGE`
/// (CI sets it from the pinned image, such as `macos-15-arm64`), else
/// `local-<os>-<arch>`, which is never committed.
pub fn runner_image() -> String {
    std::env::var("ALUMINIUM_RUNNER_IMAGE")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| format!("local-{}-{}", std::env::consts::OS, std::env::consts::ARCH))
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
    if baseline_layout != capture.layout {
        let outcome = Outcome::LayoutChanged(line_diff(&baseline_layout, &capture.layout));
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
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let layout_path = dir.join(format!("{}.layout.txt", capture.name));
    std::fs::write(&layout_path, &capture.layout)
        .map_err(|e| format!("{}: {e}", layout_path.display()))?;
    if let Some(image) = &capture.image {
        image.save(&dir.join(format!("{}.png", capture.name)))?;
    }
    Ok(())
}

/// The lines that differ, in order, `-` for `old` and `+` for `new`
/// (a positional comparison, enough to point at the moved frame).
pub fn line_diff(old: &str, new: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let mut out = String::new();
    for i in 0..a.len().max(b.len()) {
        let (x, y) = (a.get(i), b.get(i));
        if x != y {
            if let Some(x) = x {
                out.push_str(&format!("-{x}\n"));
            }
            if let Some(y) = y {
                out.push_str(&format!("+{y}\n"));
            }
        }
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

    #[test]
    fn layout_is_compared_before_pixels() {
        let dir = std::env::temp_dir().join(format!("alu-visual-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let image = Image::filled(10, 10, [255, 255, 255, 255]);
        let base = capture("Button #1 [0,0 10x10]\n", Some(image.clone()));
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
        let moved = capture("Button #1 [1,0 10x10]\n", Some(image.clone()));
        let result = compare(moved, &dir, &Tolerance::default());
        assert!(
            matches!(&result.outcome, Outcome::LayoutChanged(d) if d.contains("+Button #1 [1,0"))
        );
        assert!(result.outcome.failed());
        // Same layout, different pixels: a pixel comparison.
        let mut changed = image.clone();
        changed.fill_rect(0, 0, 5, 5, [0, 0, 0, 255]);
        let result = compare(
            capture("Button #1 [0,0 10x10]\n", Some(changed)),
            &dir,
            &Tolerance::default(),
        );
        assert!(matches!(&result.outcome, Outcome::Pixels(d) if d.failed));
        // Same layout, no pixels: reported, not failed.
        let result = compare(
            capture("Button #1 [0,0 10x10]\n", None),
            &dir,
            &Tolerance::default(),
        );
        assert!(matches!(result.outcome, Outcome::NoPixels(_)) && !result.outcome.failed());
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
            assert!(runner_image().starts_with("local-"));
        }
    }
}
